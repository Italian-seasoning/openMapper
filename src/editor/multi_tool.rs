//! The Roads tool's Multi-Spline tool: a set of spline types (`crate::multispline::Layout`)
//! drawn along one line, every row laid at once as the line's parallel at its offset, with the
//! same heights across the set; one undo step a click. Ends of a row that land on a free end
//! of the map are linked to it. Also the selected splines made parallel to one of them.

use std::cell::Cell;

use super::*;
use crate::multispline::{align, geom, Layout, Saved};

/// How near a row's end must come to a free end of the map to be linked to it (m), and how
/// far their ways may differ (degrees).
const LINK_REACH: f64 = 0.6;
const LINK_TURN: f64 = 25.0;

/// More selected splines than this and "Make parallel" is not worked out every frame.
pub const PREVIEW_LIMIT: usize = 400;

/// A free spline end: where it is, the way a road goes on from it, which end of which spline,
/// and its type.
#[derive(Debug, Clone)]
struct FreeEnd {
    pos: DVec3,
    heading: f64,
    file: String,
}

/// The set as the next click lays it.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// The line drawn, cut into pieces, and the heights (and climb) at their joints.
    guide: Vec<Seg>,
    profile: Vec<(f64, f64)>,
    /// Each row's pieces, the way the line is drawn.
    rows: Vec<Vec<Seg>>,
    /// It ends on a free end of the map: drawing stops there.
    ends_on: bool,
    /// Why it cannot be laid.
    pub problem: Option<&'static str>,
}

/// The tool's state.
#[derive(Default)]
pub struct Multi {
    /// The tool is on (the Roads tool's clicks draw sets).
    pub on: bool,
    pub layout: Layout,
    /// The layouts kept by name (read from the content folder when first wanted).
    pub saved: Option<Saved>,
    /// The name typed to keep the layout under.
    pub name: String,
    /// Where the line drawn starts, and the way it must leave there when that is fixed (from a
    /// free end, or on from the set laid last).
    start: Option<(DVec3, Option<f64>)>,
    pub plan: Option<Plan>,
    /// The free end the cursor is on.
    snap: Option<DVec3>,
    /// Whether another Roads tool (bus bay, fork, roundabout) was on last frame.
    pub others_were: bool,
    // making the selected splines parallel
    pub align: align::Params,
    pub align_preview: bool,
    /// The splines the chains would become, drawn while `align_shown` is set (the properties
    /// show the section this frame).
    pub align_ghost: Vec<MapSpline>,
    pub align_shown: Cell<bool>,
    /// The spline that was selected alone when others were Shift-clicked to it: the reference
    /// of Make parallel (the properties show the one clicked last).
    pub align_first: Option<(TileKey, i64)>,
    /// Half the width each spline type draws (lower-case path), read from its model: the
    /// catalogue may not know it yet.
    widths: std::collections::HashMap<String, f64>,
}

impl Multi {
    /// A set is being drawn (its line has a start).
    pub fn drawing(&self) -> bool {
        self.start.is_some()
    }

    /// Drawing stops (the sets laid stay).
    pub fn stop(&mut self) {
        self.start = None;
        self.plan = None;
    }
}

/// Row `i`'s pieces and heights the way it is laid: a row running back is turned round, its
/// heights with it.
fn row_laid(plan: &Plan, i: usize, reverse: bool) -> (Vec<Seg>, Vec<(f64, f64)>) {
    if !reverse {
        return (plan.rows[i].clone(), plan.profile.clone());
    }
    (geom::reverse_all(&plan.rows[i]), plan.profile.iter().rev().map(|(z, g)| (*z, -g)).collect())
}

/// How much a rise per metre of the line drawn is per metre of row `j` of its pieces: an
/// outer arc is longer and climbs as high, so less steeply.
fn climb_scale(plan: &Plan, laid: &[Seg], j: usize, reverse: bool) -> f64 {
    let gi = if reverse { plan.guide.len() - 1 - j } else { j };
    plan.guide[gi].length / laid[j].length.max(1e-6)
}

impl Editor {
    /// The widths of the set's spline types and of the selected splines', read from their
    /// models as they come in (every tick: the models load in the background).
    pub(super) fn multi_learn(&mut self, assets: &mut Assets) {
        if !self.multi.on && self.selected_splines_up_to(PREVIEW_LIMIT) < 2 {
            return;
        }
        let mut files: Vec<String> = self.multi.layout.rows.iter().map(|r| r.file.clone()).collect();
        if let Some(doc) = self.doc.as_ref() {
            files.extend(self.selection().iter().take(PREVIEW_LIMIT).filter_map(|s| if let Sel::Spline(k, id) = s { doc.spline(*k, *id).map(|x| x.file.clone()) } else { None }));
        }
        for f in files {
            let key = f.to_lowercase();
            if !self.multi.widths.contains_key(&key) {
                if let Some(m) = assets.spline(&f) {
                    self.multi.widths.insert(key, m.half_width as f64);
                }
            }
        }
        // (each row as wide as its model draws)
        for r in self.multi.layout.rows.iter_mut() {
            if let Some(w) = self.multi.widths.get(&r.file.to_lowercase()) {
                r.half = *w;
            }
        }
    }

    /// How many splines are selected, counted no further than `max` + 1.
    fn selected_splines_up_to(&self, max: usize) -> usize {
        self.selection().iter().filter(|s| matches!(s, Sel::Spline(..))).take(max + 1).count()
    }

    /// A free end near `p` (not one of the editor's own helper splines).
    fn free_end_near(&self, assets: &mut Assets, p: DVec2, within: f64) -> Option<FreeEnd> {
        let doc = self.doc.as_ref()?;
        let mut best: Option<(f64, FreeEnd)> = None;
        for (k, t) in &doc.tiles {
            let org = tile_origin(*k);
            for s in t.tile.splines.iter().filter(|s| !s.deleted && (s.prev_id == 0 || s.next_id == 0)) {
                if !roads::can_reach(DVec2::new(org.x + s.pos[0], org.y + s.pos[1]), s.length, p, within) {
                    continue;
                }
                if assets.spline(&s.file).map(|m| m.def.only_editor).unwrap_or(false) {
                    continue;
                }
                let c = omsi_geometry::SplineCurve::from_map(s, org);
                for (free, q, heading) in [(s.prev_id == 0, c.point_at(0.0), roads::norm_deg(s.heading + 180.0)), (s.next_id == 0, c.end_point(), roads::norm_deg(c.heading_at(s.length)))] {
                    let d = (q.truncate() - p).length();
                    if free && d < within && best.as_ref().map(|b| d < b.0).unwrap_or(true) {
                        best = Some((d, FreeEnd { pos: q, heading, file: s.file.clone() }));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// The free end lying at `p` whose road goes on about `away` from it: (tile, spline, at its end).
    fn end_to_link(&self, p: DVec2, away: f64) -> Option<(TileKey, i64, bool)> {
        let doc = self.doc.as_ref()?;
        let mut best: Option<(f64, (TileKey, i64, bool))> = None;
        for (k, t) in &doc.tiles {
            if !roads::tile_near(tile_origin(*k), tile_size(), p, LINK_REACH) {
                continue;
            }
            let org = tile_origin(*k);
            for s in t.tile.splines.iter().filter(|s| !s.deleted && (s.prev_id == 0 || s.next_id == 0)) {
                if !roads::can_reach(DVec2::new(org.x + s.pos[0], org.y + s.pos[1]), s.length, p, LINK_REACH) {
                    continue;
                }
                let c = omsi_geometry::SplineCurve::from_map(s, org);
                for (free, at_end, q, heading) in [(s.prev_id == 0, false, c.point_at(0.0), s.heading + 180.0), (s.next_id == 0, true, c.end_point(), c.heading_at(s.length))] {
                    let d = (q.truncate() - p).length();
                    if free && d < LINK_REACH && roads::signed_deg(heading - away).abs() < LINK_TURN && best.map(|b| d < b.0).unwrap_or(true) {
                        best = Some((d, (*k, s.id, at_end)));
                    }
                }
            }
        }
        best.map(|b| b.1)
    }

    /// The row an end of type `file` is met by: the first of that type, else the row nearest
    /// the line drawn.
    fn row_for(&self, file: &str, offsets: &[f64]) -> usize {
        let rows = &self.multi.layout.rows;
        rows.iter().position(|r| r.file.eq_ignore_ascii_case(file)).unwrap_or_else(|| (0..offsets.len()).min_by(|a, b| offsets[*a].abs().total_cmp(&offsets[*b].abs())).unwrap_or(0))
    }

    fn multi_ready(&self) -> bool {
        !self.multi.layout.rows.is_empty() && self.multi.layout.rows.iter().all(|r| !r.file.is_empty())
    }

    /// The set the cursor would lay now (the Roads tool's hover while the tool is on).
    pub(super) fn plan_multi(&mut self, assets: &mut Assets) {
        self.multi.plan = None;
        self.multi.snap = None;
        let Some(c) = self.cursor else { return };
        if !self.multi_ready() {
            return;
        }
        self.multi_learn(assets);
        let offsets = self.multi.layout.offsets();
        let start = self.multi.start;
        let end = if self.snap_roads && !self.ctrl_held { self.free_end_near(assets, c.truncate(), 4.0) } else { None };
        // (the ends the set starts from are not where it goes: those at its rows' starts when
        // its way there is known, else at the start itself)
        let end = end.filter(|e| match start {
            Some((p, Some(h))) => offsets.iter().all(|o| (e.pos.truncate() - (p.truncate() + roads::right(h) * *o)).length() > 1.0),
            Some((p, None)) => (e.pos.truncate() - p.truncate()).length() > 1.0,
            None => true,
        });
        self.multi.snap = end.as_ref().map(|e| e.pos);
        let Some((p0, h0)) = start else { return };
        let Some(doc) = self.doc.as_ref() else { return };
        let from = Anchor { pos: p0, heading: h0.unwrap_or(0.0), ..Default::default() };
        let (segs, z1, ends_on) = match &end {
            // onto an end: the row of its type (or the middle one) arrives on it, along it
            Some(e) => {
                let r = self.row_for(&e.file, &offsets);
                let arrive = roads::norm_deg(e.heading + 180.0);
                let target = e.pos.truncate() - roads::right(arrive) * offsets[r];
                let onto = Anchor { pos: DVec3::new(target.x, target.y, e.pos.z), heading: e.heading, ..Default::default() };
                (roads::plan(&from, h0.is_some(), target, Some(&onto)), e.pos.z, true)
            }
            None => {
                let mut target = self.snap_point(c.truncate());
                if h0.is_none() && self.snap_angle {
                    let d = target - p0.truncate();
                    target = p0.truncate() + roads::dir(snap_deg(roads::heading_of(d), self.angle_step)) * d.length();
                }
                let segs = match h0 {
                    // (Shift: straight on)
                    Some(h) if self.straight_lock => Some(vec![Seg { start: p0.truncate(), heading: h, length: (target - p0.truncate()).dot(roads::dir(h)), radius: 0.0 }]).filter(|s| s[0].length > 0.5),
                    Some(h) => roads::arc_to(p0.truncate(), h, target).map(|s| vec![s]),
                    None => roads::straight(p0.truncate(), target).map(|s| vec![s]),
                };
                let end = segs.as_ref().and_then(|s| s.last()).map(|s| s.end()).unwrap_or(target);
                let z1 = if self.keep_height { p0.z + self.typed_rise() } else if !self.auto_terrain { p0.z } else { doc.ground(end) };
                (segs, z1, false)
            }
        };
        let Some(segs) = segs.filter(|s| roads::total_length(s) <= crate::draw::MAX_LENGTH) else { return };
        let guide = roads::split(&segs, 50.0);
        let profile = self.road_heights(assets, doc, &guide, p0.z, z1);
        let mut problem = None;
        let rows = offsets
            .iter()
            .map(|off| {
                geom::offset_all(&guide, *off).unwrap_or_else(|| {
                    problem = Some(tr("A bend is too tight for the rows on its inner side: draw it wider or bring the rows closer", "Поворот слишком крутой для рядов с внутренней стороны: рисуйте шире или сблизьте ряды"));
                    Vec::new()
                })
            })
            .collect();
        self.multi.plan = Some(Plan { guide, profile, rows, ends_on, problem });
    }

    /// A click of the tool: the line's start, or the set laid along the line to here.
    pub(super) fn multi_click(&mut self, assets: &mut Assets) {
        if !self.multi_ready() {
            self.toast(tr("Add the spline types of the set first (pick one in the catalogue, then Add)", "Сначала добавьте типы сплайнов набора (выберите тип в каталоге, затем «Добавить»)"));
            return;
        }
        let Some(c) = self.cursor else { return };
        if self.multi.start.is_none() {
            let offsets = self.multi.layout.offsets();
            let end = if self.snap_roads && !self.ctrl_held { self.free_end_near(assets, c.truncate(), 4.0) } else { None };
            self.multi.start = Some(match end {
                // from a free end: its row goes on from it, the others beside it
                Some(e) => {
                    let r = self.row_for(&e.file, &offsets);
                    let p = e.pos.truncate() - roads::right(e.heading) * offsets[r];
                    (DVec3::new(p.x, p.y, e.pos.z), Some(e.heading))
                }
                None => {
                    let q = self.snap_point(c.truncate());
                    (DVec3::new(q.x, q.y, self.doc.as_ref().map(|d| d.ground(q)).unwrap_or(c.z)), None)
                }
            });
            self.plan_multi(assets);
            return;
        }
        let Some(plan) = self.multi.plan.clone() else {
            self.error(tr("That bend is too sharp", "Слишком крутой поворот"));
            return;
        };
        if let Some(why) = plan.problem {
            self.error(why);
            return;
        }
        if let Some(made) = self.lay_set(assets, &plan) {
            self.toast(format!("{} {made}", tr("Splines laid side by side:", "Сплайнов уложено рядом:")));
        }
        let last = *plan.guide.last().unwrap();
        let z = plan.profile.last().map(|p| p.0).unwrap_or(0.0);
        self.multi.start = (!plan.ends_on && self.keep_drawing).then(|| (DVec3::new(last.end().x, last.end().y, z), Some(last.end_heading())));
        self.multi.plan = None;
        self.plan_multi(assets);
    }

    /// Lay every row of a planned set, linked to the free ends its rows start and end on; one
    /// undo step. How many splines.
    pub(super) fn lay_set(&mut self, assets: &mut Assets, plan: &Plan) -> Option<usize> {
        let layout = self.multi.layout.clone();
        // (every piece on the map, or nothing is laid)
        let doc = self.doc.as_ref()?;
        for p in plan.rows.iter().flatten() {
            let ahead = p.start + roads::dir(p.heading) * (p.length * 0.5).min(0.5);
            if !doc.tiles.contains_key(&tile_of(p.start)) && !doc.tiles.contains_key(&tile_of(ahead)) {
                self.error(tr("The set leaves the map: add tiles there first", "Набор выходит за карту: сначала добавьте тайлы"));
                return None;
            }
        }
        let (h0, h1) = (plan.guide[0].heading, plan.guide.last().unwrap().end_heading());
        // where each row meets free ends, found before any row is laid (each is its own row's)
        let links: Vec<(Option<(TileKey, i64, bool)>, Option<(TileKey, i64, bool)>)> = plan
            .rows
            .iter()
            .map(|r| (self.end_to_link(r[0].start, h0), self.end_to_link(r.last().unwrap().end(), h1 + 180.0)))
            .collect();
        self.history.begin(tr("Build splines side by side", "Строительство сплайнов рядом"));
        let doc = self.doc.as_mut()?;
        let keys: Vec<TileKey> = doc.tiles.keys().copied().collect();
        for k in keys {
            self.history.touch_tile(doc, k);
        }
        self.history.touch_global(doc);
        let follow = self.follow_ground && self.auto_terrain && !self.keep_height && !self.snap_surface;
        let mut count = 0;
        for (i, row) in layout.rows.iter().enumerate().take(plan.rows.len().min(links.len())) {
            let (laid, profile) = row_laid(plan, i, row.reverse);
            let (first, last) = if row.reverse { (links[i].1, links[i].0) } else { (links[i].0, links[i].1) };
            let at = |l: Option<(TileKey, i64, bool)>| Anchor { spline: l, ..Default::default() };
            // (going on from a spline of its own type, the row takes that one's mirror, which
            // already has the row's: turned again it would flip on every other stretch)
            let inherits = first.and_then(|(k, id, _)| self.doc.as_ref()?.spline(k, id)).is_some_and(|s| s.file.eq_ignore_ascii_case(&row.file));
            let Some(made) = self.lay_road_with(assets, &row.file, &laid, 0.0, 0.0, at(first), Some(at(last)), row.half, Some(profile)) else { continue };
            let doc = self.doc.as_mut()?;
            let mut curves = Vec::new();
            for (j, &(k, id)) in made.iter().enumerate() {
                let f = climb_scale(plan, &laid, j, row.reverse);
                if let Some(s) = doc.tiles.get_mut(&k).and_then(|t| t.tile.splines.iter_mut().find(|s| s.id == id)) {
                    s.grad_start *= f;
                    s.grad_end *= f;
                    if !inherits {
                        s.mirror ^= row.mirror;
                    }
                    curves.push(omsi_geometry::SplineCurve::from_map(s, tile_origin(k)));
                }
            }
            // (the ground under each row brought to it, as a road drawn alone has it)
            if follow {
                conform_ground(doc, &curves, row.half);
            }
            count += made.len();
        }
        self.finish_step();
        Some(count)
    }

    /// The set being drawn, over the view: each row as it will be, the line drawn, its start
    /// and the free end the cursor is on.
    pub(super) fn multi_extras(&self, x: &mut FrameExtras, cam: &crate::camera::Camera, w: f32, dw: f32) {
        let green = [0.35, 0.85, 0.45, 1.0];
        if let Some(e) = self.multi.snap {
            disc(&mut x.overlay, cam, e, dw * 2.5, green);
        }
        if let Some((p, _)) = self.multi.start {
            disc(&mut x.overlay, cam, p, dw * 1.5, green);
        }
        let Some(plan) = &self.multi.plan else { return };
        let tint = if plan.problem.is_some() { [0.95, 0.3, 0.25, 0.3] } else { [0.35, 0.85, 0.45, 0.25] };
        // (the plan's rows: the layout may have a row more or less until it is planned again)
        for (i, row) in self.multi.layout.rows.iter().enumerate().take(plan.rows.len()) {
            if plan.rows[i].is_empty() {
                continue;
            }
            let (laid, profile) = row_laid(plan, i, row.reverse);
            for (j, p) in laid.iter().enumerate() {
                let mut s = piece_spline(&row.file, p, &profile, j, DVec2::ZERO);
                let f = climb_scale(plan, &laid, j, row.reverse);
                s.grad_start *= f;
                s.grad_end *= f;
                s.mirror = row.mirror;
                s.pos[2] += 0.02;
                x.ghost_splines.push((row.file.clone(), s, tint));
            }
        }
        // the line drawn
        for (i, p) in plan.guide.iter().enumerate() {
            let shown = omsi_geometry::SplineCurve::from_map(&piece_spline("", p, &plan.profile, i, DVec2::ZERO), DVec2::ZERO);
            let n = (p.length / 2.0).ceil().max(1.0) as usize;
            for j in 0..n {
                let a = shown.point_at(p.length * j as f64 / n as f64);
                let b = shown.point_at(p.length * (j + 1) as f64 / n as f64);
                line(&mut x.overlay, cam, a + DVec3::Z * 0.3, b + DVec3::Z * 0.3, w * 0.6, [1.0, 1.0, 1.0, 0.5]);
            }
        }
    }

    // ------------------------------------------------------------ making parallel

    /// The reference of Make parallel: the spline selected first, if it still is, else the one
    /// in the properties.
    pub fn align_reference(&self) -> Option<(TileKey, i64)> {
        let sels = self.selection();
        self.multi.align_first.filter(|&(k, id)| sels.contains(&Sel::Spline(k, id))).or(match self.selected {
            Some(Sel::Spline(k, id)) => Some((k, id)),
            _ => None,
        })
    }

    /// The selected chains laid again parallel to the selected spline (the reference), as the
    /// settings say.
    pub fn align_plan(&self, lib: &Library) -> Result<Vec<align::Moved>, &'static str> {
        let Some(doc) = self.doc.as_ref() else { return Err("") };
        let Some((k, id)) = self.align_reference() else {
            return Err(tr("Select the reference spline first, then the others", "Сначала выделите опорный сплайн, затем остальные"));
        };
        let half = |f: &str| self.multi.widths.get(&f.to_lowercase()).copied().or_else(|| lib.find(f).map(|a| a.half_width as f64)).unwrap_or(0.0);
        align::plan(doc, &self.selection(), (k, id), &half, &self.multi.align)
    }

    /// Make the selected splines parallel to the reference; one undo step. How many chains.
    pub fn align_selected(&mut self, lib: &Library) -> usize {
        let plan = match self.align_plan(lib) {
            Ok(p) => p,
            Err(e) => {
                self.error(e);
                return 0;
            }
        };
        let Some(doc) = self.doc.as_mut() else { return 0 };
        self.history.begin(tr("Make parallel", "Сделать параллельными"));
        let keys: Vec<TileKey> = doc.tiles.keys().copied().collect();
        for k in keys {
            self.history.touch_tile(doc, k);
        }
        self.history.touch_global(doc);
        let mut made = Vec::new();
        for m in &plan {
            match crate::multispline::align::apply(doc, m) {
                Ok(v) => made.extend(v),
                Err(e) => {
                    self.history.rollback(doc);
                    self.error(e);
                    return 0;
                }
            }
        }
        self.history.commit();
        let reference = self.selected.into_iter();
        self.set_selection(reference.chain(made.into_iter().map(|(k, id)| Sel::Spline(k, id))).collect());
        plan.len()
    }

    /// The chains as they would be made parallel, over the view, while the properties show it.
    pub(super) fn align_extras(&self, x: &mut FrameExtras) {
        if !self.multi.align_shown.replace(false) || !self.multi.align_preview {
            return;
        }
        for s in &self.multi.align_ghost {
            let mut s = s.clone();
            s.pos[2] += 0.03;
            x.ghost_splines.push((s.file.clone(), s, [0.35, 0.7, 1.0, 0.35]));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::multispline::{Between, Guide, Row};
    use crate::selection::tests::{add_spline, flat_map};

    fn editor(doc: Document) -> (Editor, Assets, Library) {
        let mut ed = Editor::default();
        ed.open(doc);
        ed.set_tool(Tool::Roads);
        ed.multi.on = true;
        ed.follow_ground = false;
        let row = |file: &str, half: f64, gap: f64, reverse: bool| Row { file: file.into(), half, gap, mirror: false, reverse };
        ed.multi.layout = crate::multispline::Layout {
            name: String::new(),
            rows: vec![row("Splines\\walk.sli", 1.0, 0.0, false), row("Splines\\road.sli", 3.5, 0.5, false), row("Splines\\road.sli", 3.5, 1.0, true), row("Splines\\walk.sli", 1.0, 0.5, false)],
            between: Between::Edges,
            guide: Guide::Middle,
        };
        let assets = Assets::new(std::env::temp_dir().join("openmapper-no-omsi"), std::env::temp_dir().join("openmapper-no-content"));
        (ed, assets, Library::default())
    }

    fn curves_of(ed: &Editor, file: &str) -> Vec<omsi_geometry::SplineCurve> {
        let d = ed.doc.as_ref().unwrap();
        d.tiles.iter().flat_map(|(k, t)| t.tile.splines.iter().filter(|s| s.file == file).map(|s| omsi_geometry::SplineCurve::from_map(s, tile_origin(*k)))).collect()
    }

    /// Two clicks lay four rows along a straight, a third bends them all round: every row is
    /// a parallel of the line, at its offset, the pieces of each linked one to the next.
    #[test]
    fn a_set_is_drawn_in_parallel_round_a_bend() {
        let (mut ed, mut assets, lib) = editor(flat_map(2));
        ed.keep_drawing = true;
        ed.hover_point(&mut assets, &lib, DVec3::new(100.0, 100.0, 0.0));
        ed.left_press(&mut assets, &lib, false);
        ed.hover_point(&mut assets, &lib, DVec3::new(100.0, 160.0, 0.0));
        assert!(ed.multi.plan.as_ref().is_some_and(|p| p.problem.is_none()));
        ed.left_press(&mut assets, &lib, false);
        assert_eq!(ed.history.undo_label(), Some(tr("Build splines side by side", "Строительство сплайнов рядом")));
        // on round a bend to the right
        ed.hover_point(&mut assets, &lib, DVec3::new(160.0, 220.0, 0.0));
        ed.left_press(&mut assets, &lib, false);
        let walks = curves_of(&ed, "Splines\\walk.sli");
        let roads_ = curves_of(&ed, "Splines\\road.sli");
        // (60 m of straight and the bend are each cut in two: four pieces a row)
        assert_eq!(walks.len(), 8);
        assert_eq!(roads_.len(), 8);
        // the set is 2 + 0.5 + 7 + 1 + 7 + 0.5 + 2 = 20 m wide, its middle drawn: the first
        // pavement's line 9 m left, the second road's 4.5 m right
        let a = walks.iter().find(|c| (c.start.y - 100.0).abs() < 1e-6 && c.start.x < 100.0).unwrap();
        assert!((a.start.x - 91.0).abs() < 1e-6, "{:?}", a.start);
        // the bend: every row a parallel of the line drawn, its radius the offset less or more
        let d = ed.doc.as_ref().unwrap();
        let mut radii: Vec<f64> = d.tiles[&(0, 0)].tile.splines.iter().filter(|s| s.radius != 0.0).map(|s| s.radius.abs()).collect();
        radii.sort_by(f64::total_cmp);
        radii.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(radii.len(), 4, "{radii:?}");
        assert!((radii[3] - radii[0] - 18.0).abs() < 1e-6, "9 m each side: {radii:?}");
        // the reversed road runs south, its pieces linked end to start the way it runs
        let back: Vec<&MapSpline> = d.tiles[&(0, 0)].tile.splines.iter().filter(|s| s.file.contains("road") && roads::signed_deg(s.heading).abs() > 179.0 && (s.pos[1] - 160.0).abs() < 1e-6).collect();
        assert_eq!(back.len(), 1, "the straight of the road running back, from where the bend starts");
        let rest = d.find_spline(back[0].prev_id).expect("its bend comes before it");
        assert_eq!(rest.1.next_id, back[0].id);
        let end = omsi_geometry::SplineCurve::from_map(rest.1, tile_origin(rest.0)).end_point();
        assert!((end.truncate() - DVec2::new(back[0].pos[0], back[0].pos[1])).length() < 1e-6);
        // one undo takes the bend's four rows away, the straight's stay
        ed.undo();
        assert_eq!(curves_of(&ed, "Splines\\walk.sli").len(), 4);
    }

    /// Started on a road's free end, the set goes on from it: the row of the road's type
    /// continues it and is linked to it.
    #[test]
    fn a_set_goes_on_from_a_road_end() {
        let mut doc = flat_map(2);
        add_spline(&mut doc, (0, 0), 1, 150.0, 40.0, 0.0, 60.0, 0, 0);
        let (mut ed, mut assets, lib) = editor(doc);
        ed.multi.layout.rows[2].reverse = false;
        ed.keep_drawing = false;
        ed.hover_point(&mut assets, &lib, DVec3::new(151.0, 101.0, 0.0));
        ed.left_press(&mut assets, &lib, false);
        ed.hover_point(&mut assets, &lib, DVec3::new(140.0, 160.0, 0.0));
        ed.left_press(&mut assets, &lib, false);
        assert!(!ed.multi.drawing(), "drawing stops with Keep drawing off");
        let d = ed.doc.as_ref().unwrap();
        let next = d.spline((0, 0), 1).unwrap().next_id;
        assert_ne!(next, 0, "the road was not linked on");
        let (k, s) = d.find_spline(next).unwrap();
        assert_eq!(s.prev_id, 1);
        assert!(s.file.contains("road"));
        let c = omsi_geometry::SplineCurve::from_map(s, tile_origin(k));
        assert!((c.point_at(0.0).truncate() - DVec2::new(150.0, 100.0)).length() < 1e-6);
        assert!(roads::signed_deg(c.heading_deg).abs() < 1e-6, "on along the road's way");
    }

    /// A footway drawn askew beside a road is laid again 5 m from it, exactly parallel, and
    /// one undo puts it back.
    #[test]
    fn make_parallel_is_one_undo_step() {
        let mut doc = flat_map(1);
        add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 80.0, 0, 0);
        doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.push(MapSpline { file: "Splines\\walk.sli".into(), id: 2, pos: [104.0, 105.0, 0.0], heading: 2.0, length: 60.0, ..Default::default() });
        let (mut ed, _, lib) = editor(doc);
        ed.multi.on = false;
        ed.set_tool(Tool::Select);
        ed.set_selection(vec![Sel::Spline((0, 0), 1), Sel::Spline((0, 0), 2)]);
        ed.multi.align = align::Params { spacing: align::Spacing::Step, step: 5.0, between: Between::Centres, heights: true };
        assert_eq!(ed.align_selected(&lib), 1);
        let s = ed.doc.as_ref().unwrap().spline((0, 0), 2).unwrap().clone();
        assert!((s.pos[0] - 105.0).abs() < 1e-9 && roads::signed_deg(s.heading).abs() < 1e-9, "{:?} {}", s.pos, s.heading);
        assert!((s.pos[1] - 105.0).abs() < 0.2, "it starts where it started along the road: {:?}", s.pos);
        ed.undo();
        let s = ed.doc.as_ref().unwrap().spline((0, 0), 2).unwrap();
        assert_eq!((s.pos[0], s.heading), (104.0, 2.0));
    }

    #[test]
    fn too_tight_a_bend_for_the_inner_rows_is_refused() {
        let (mut ed, mut assets, lib) = editor(flat_map(2));
        ed.keep_drawing = true;
        ed.hover_point(&mut assets, &lib, DVec3::new(100.0, 100.0, 0.0));
        ed.left_press(&mut assets, &lib, false);
        ed.hover_point(&mut assets, &lib, DVec3::new(100.0, 140.0, 0.0));
        ed.left_press(&mut assets, &lib, false);
        let before = curves_of(&ed, "Splines\\road.sli").len();
        // a bend of 6 m radius to the right, the set 9 m to each side of it
        ed.hover_point(&mut assets, &lib, DVec3::new(112.0, 146.0, 0.0));
        assert!(ed.multi.plan.as_ref().is_some_and(|p| p.problem.is_some()));
        ed.left_press(&mut assets, &lib, false);
        assert_eq!(curves_of(&ed, "Splines\\road.sli").len(), before);
        ed.cancel();
        assert!(!ed.multi.drawing());
    }
}
