//! Several selected splines reshaped together by their grips: with two or more splines
//! selected (a road and its pavements, two tracks) every one shows its balls, and dragging a
//! ball of one drags the matching ball of each of the others beside it the same way. Each
//! follower's ball keeps its place in the dragged one's frame (as far to the side, as far
//! ahead) and arrives turned as the dragged end turned, so splines that lay parallel stay
//! parallel: round a bend they become arcs round the same centre. The ends that stay keep
//! their place and heading. One undo step for all.

use super::*;

/// More selected splines than this and their balls are not shown (a box over a district).
pub const MULTI_GRIPS: usize = 16;

/// How far beside the dragged ball a follower's may lie (m).
const SIDE_REACH: f64 = 80.0;

/// A spline counted as parallel on its own (nothing else selected): beside this one, not
/// part of the same road, at about the same height. Wider than a carriageway, short of the
/// next street.
const AUTO_SIDE: f64 = 45.0;
/// The two ends' side offsets may differ by this much and still be parallel (m).
const AUTO_SLACK: f64 = 2.0;
/// A deck and the road under it are not one set.
const AUTO_HEIGHT: f64 = 3.0;

/// A grip's place and the way out of its spline there (for the middle, the way it runs).
fn grip_frame(doc: &Document, k: TileKey, id: i64, h: Handle) -> Option<(DVec3, f64)> {
    let s = doc.spline(k, id)?;
    let c = omsi_geometry::SplineCurve::from_map(s, tile_origin(k));
    Some(match h {
        Handle::Start => (c.point_at(0.0), roads::norm_deg(s.heading + 180.0)),
        Handle::End => (c.end_point(), roads::norm_deg(c.heading_at(s.length))),
        Handle::Mid => (c.point_at(s.length * 0.5), roads::norm_deg(c.heading_at(s.length * 0.5))),
    })
}

/// The point and heading `at` metres along arcs.
fn along(segs: &[Seg], at: f64) -> Option<(DVec2, f64)> {
    let mut acc = 0.0;
    for s in segs {
        if at <= acc + s.length + 1e-9 {
            let t = (at - acc).clamp(0.0, s.length);
            return Some((s.point(t), s.heading_at(t)));
        }
        acc += s.length;
    }
    segs.last().map(|s| (s.end(), s.end_heading()))
}

/// One end of a spline: where it is and the heading the road runs there.
struct Tip {
    pos: DVec3,
    heading: f64,
}

fn tips_of(doc: &Document, k: TileKey, id: i64) -> Option<(Tip, Tip, i64, i64)> {
    let s = doc.spline(k, id)?;
    let c = omsi_geometry::SplineCurve::from_map(s, tile_origin(k));
    let start = Tip { pos: c.point_at(0.0), heading: roads::norm_deg(s.heading) };
    let end = Tip { pos: c.end_point(), heading: roads::norm_deg(c.heading_at(s.length)) };
    Some((start, end, s.prev_id, s.next_id))
}

/// How strictly two ends have to line up to count as parallel.
#[derive(Clone, Copy)]
struct Tol {
    angle: f64,
    height: f64,
    side: f64,
    along_min: f64,
    along_frac: f64,
}

const TIGHT: Tol = Tol { angle: 18.0, height: AUTO_HEIGHT, side: AUTO_SIDE, along_min: 8.0, along_frac: 0.25 };

/// Side offset (m, to the right of `a`) when `b` lies beside `a`. `opposite`: `b` runs back
/// along `a`.
fn beside(a: &Tip, b: &Tip, length: f64, opposite: bool, tol: Tol) -> Option<f64> {
    let aim = if opposite { roads::norm_deg(a.heading + 180.0) } else { a.heading };
    let turn = roads::signed_deg(b.heading - aim).abs();
    if turn > tol.angle {
        return None;
    }
    let d = b.pos.truncate() - a.pos.truncate();
    let fwd = d.dot(roads::dir(a.heading));
    let side = d.dot(roads::right(a.heading));
    let along = (tol.along_frac * length).max(tol.along_min);
    if fwd.abs() > along || side.abs() < 0.3 || side.abs() > tol.side || (b.pos.z - a.pos.z).abs() > tol.height {
        return None;
    }
    Some(side)
}

fn lines_up(a0: &Tip, a1: &Tip, b0: &Tip, b1: &Tip, length: f64, tol: Tol, slack: f64) -> bool {
    let same = beside(a0, b0, length, false, tol).zip(beside(a1, b1, length, false, tol));
    let back = beside(a0, b1, length, true, tol).zip(beside(a1, b0, length, true, tol));
    same.or(back).is_some_and(|(s0, s1)| (s0 - s1).abs() <= slack)
}

/// Every spline id of the road `id` belongs to, walking both ways.
fn road_ids(doc: &Document, id: i64) -> std::collections::HashSet<i64> {
    let mut ids = std::collections::HashSet::new();
    ids.insert(id);
    let Some((_, s)) = doc.find_spline(id) else { return ids };
    for first in [s.next_id, s.prev_id] {
        let mut from = id;
        let mut cur = first;
        for _ in 0..4096 {
            if cur == 0 || !ids.insert(cur) {
                break;
            }
            let Some((_, sp)) = doc.find_spline(cur) else { break };
            let next = if sp.prev_id == from { sp.next_id } else if sp.next_id == from { sp.prev_id } else { 0 };
            from = cur;
            cur = next;
        }
    }
    ids
}

impl Editor {
    /// Which end of `mate` lies beside the end `at_end` of `(k, id)`, and whether it runs
    /// the same way there.
    pub(super) fn parallel_end(&self, k: TileKey, id: i64, at_end: bool, mate: (TileKey, i64)) -> Option<(bool, bool)> {
        let doc = self.doc.as_ref()?;
        let (a0, a1, _, _) = tips_of(doc, k, id)?;
        let (b0, b1, _, _) = tips_of(doc, mate.0, mate.1)?;
        let a = if at_end { &a1 } else { &a0 };
        let length = doc.spline(k, id).map(|s| s.length).unwrap_or(0.0);
        for (tip, at_their_end) in [(&b1, true), (&b0, false)] {
            if beside(a, tip, length, false, TIGHT).is_some() {
                return Some((at_their_end, true));
            }
            if beside(a, tip, length, true, TIGHT).is_some() {
                return Some((at_their_end, false));
            }
        }
        None
    }

    /// Selected splines an edit of `(k, id)` changes with it. Nothing unselected is included.
    /// Both ends side by side (about 0.3 to 45 m), the same way or back, within about 3 m of
    /// height. The next piece of the same road is not one of them.
    pub fn edit_mates(&self, k: TileKey, id: i64) -> Vec<(TileKey, i64)> {
        let Some(doc) = self.doc.as_ref() else { return Vec::new() };
        let Some((a0, a1, _, _)) = tips_of(doc, k, id) else { return Vec::new() };
        let length = doc.spline(k, id).map(|s| s.length).unwrap_or(0.0);
        let mine = road_ids(doc, id);
        let mut mates = Vec::new();
        for s in self.selection() {
            let Sel::Spline(bk, bid) = s else { continue };
            if (bk, bid) == (k, id) || mine.contains(&bid) {
                continue;
            }
            let Some((b0, b1, _, _)) = tips_of(doc, bk, bid) else { continue };
            if lines_up(&a0, &a1, &b0, &b1, length, TIGHT, AUTO_SLACK) {
                mates.push((bk, bid));
            }
        }
        mates
    }

    /// The selection is parallel splines and nothing else: the properties are the ordinary
    /// ones of the spline in the panel, and they change the whole set.
    pub fn moves_as_one_spline(&self) -> bool {
        let Some(Sel::Spline(k, id)) = self.selected else { return false };
        let mates = self.edit_mates(k, id);
        let mut n = 0;
        for s in self.selection() {
            match s {
                Sel::Spline(a, b) if (a, b) == (k, id) || mates.contains(&(a, b)) => n += 1,
                _ => return false,
            }
        }
        (2..=MULTI_GRIPS).contains(&n)
    }

    /// Parallel edits follow only what is already selected, so a shortcut does not pull in
    /// the splines beside the selection.
    pub fn include_parallel(&mut self) {}

    /// The selected splines that show their balls together: two up to `MULTI_GRIPS`.
    pub(super) fn multi_grip_splines(&self) -> Vec<(TileKey, i64)> {
        if self.editing_paths() {
            return Vec::new();
        }
        let v: Vec<(TileKey, i64)> = self.selection().into_iter().filter_map(|s| if let Sel::Spline(k, id) = s { Some((k, id)) } else { None }).take(MULTI_GRIPS).collect();
        if v.len() >= 2 { v } else { Vec::new() }
    }

    /// The balls of the other selected splines that go with ball `h` of spline `(k, id)`: for
    /// an end, the nearer end of each spline lying beside it (not ahead of it, as the next
    /// piece of the same road is, nor linked to it); for the middle, the middle of each.
    pub(super) fn grip_followers(&self, k: TileKey, id: i64, h: Handle) -> Vec<((TileKey, i64), Handle)> {
        let mates = self.edit_mates(k, id);
        let Some(doc) = self.doc.as_ref() else { return Vec::new() };
        if mates.is_empty() {
            return Vec::new();
        }
        let (Some(a), Some((pa, ha))) = (doc.spline(k, id), grip_frame(doc, k, id, h)) else { return Vec::new() };
        let mut out = Vec::new();
        for &(bk, bid) in &mates {
            let Some(b) = doc.spline(bk, bid) else { continue };
            // (the pieces of one road: dragging a joint is the single spline's ball)
            if [a.prev_id, a.next_id].contains(&bid) || [b.prev_id, b.next_id].contains(&id) {
                continue;
            }
            let ahead = match h {
                Handle::Mid => 0.5 * a.length.max(b.length),
                _ => (0.25 * a.length.min(b.length)).max(3.0),
            };
            let hs: &[Handle] = if h == Handle::Mid { &[Handle::Mid] } else { &[Handle::Start, Handle::End] };
            let best = hs
                .iter()
                .filter_map(|&bh| {
                    let (pb, hb) = grip_frame(doc, bk, bid, bh)?;
                    let d = pb.truncate() - pa.truncate();
                    let (fwd, side) = (d.dot(roads::dir(ha)), d.dot(roads::right(ha)));
                    let turn = roads::signed_deg(hb - ha).abs();
                    // (an end must leave the same way; a middle may run either way)
                    let same_way = if h == Handle::Mid { turn < 45.0 || turn > 135.0 } else { turn < 45.0 };
                    (same_way && fwd.abs() <= ahead && side.abs() >= 0.2 && side.abs() <= SIDE_REACH).then_some((bh, d.length()))
                })
                .min_by(|x, y| x.1.total_cmp(&y.1));
            if let Some((bh, _)) = best {
                out.push(((bk, bid), bh));
            }
        }
        out
    }

    /// The dragged spline's new shape (`plan`, its ball `h` dragged) with the followers'
    /// balls carried along: each keeps its place in the dragged ball's frame and turns as it
    /// turned. A follower that cannot be bent so (too sharp, a junction holds it, it shares a
    /// piece with another) stays as it is.
    pub(super) fn with_followers(&self, mut plan: reshape::Plan, k: TileKey, id: i64, h: Handle, locked: &dyn Fn(DVec2) -> bool) -> reshape::Plan {
        let followers = self.grip_followers(k, id, h);
        let Some(doc) = self.doc.as_ref() else { return plan };
        if followers.is_empty() {
            return plan;
        }
        let Some((pa, ha)) = grip_frame(doc, k, id, h) else { return plan };
        // where the dragged ball is now and the way out there
        let Some(mine) = plan.pieces.iter().find(|p| p.key == k && p.id == id) else { return plan };
        let now = match h {
            Handle::End => mine.segs.last().map(|s| (s.end(), s.end_heading())),
            Handle::Start => mine.segs.first().map(|s| (s.start, roads::norm_deg(s.heading + 180.0))),
            Handle::Mid => along(&mine.segs, roads::total_length(&mine.segs) * 0.5),
        };
        let Some((pa2, ha2)) = now else { return plan };
        let turn = roads::signed_deg(ha2 - ha);
        let ground = |q: DVec2| doc.ground(q);
        for ((bk, bid), bh) in followers {
            let Some((pb, hb)) = grip_frame(doc, bk, bid, bh) else { continue };
            let to = pa2 + roads::turn_cw(pb.truncate() - pa.truncate(), turn);
            let theirs = match bh {
                Handle::Start | Handle::End => {
                    let at_end = bh == Handle::End;
                    let Some(b) = doc.spline(bk, bid) else { continue };
                    if (if at_end { b.next_id } else { b.prev_id }) == 0 && locked(pb.truncate()) {
                        continue;
                    }
                    // (arriving turned as the dragged end turned: parallel stays parallel)
                    reshape::drag_end_aligned(doc, bk, bid, at_end, to, roads::norm_deg(hb + turn), &ground, locked).or_else(|_| reshape::drag_end(doc, bk, bid, at_end, to, &ground, locked))
                }
                Handle::Mid => reshape::drag_mid(doc, bk, bid, to, locked),
            };
            let Ok(theirs) = theirs else { continue };
            if theirs.pieces.iter().any(|p| plan.pieces.iter().any(|q| q.id == p.id)) {
                continue;
            }
            plan.pieces.extend(theirs.pieces);
        }
        plan
    }

    /// After `(k, id)`'s end moved from `old_end` (running at `old_h`) to where it is now,
    /// carry each parallel spline's matching end so the set stays side by side.
    pub(super) fn follow_parallel_end(&mut self, k: TileKey, id: i64, mates: &[(TileKey, i64)], old_end: DVec3, old_h: f64) {
        let Some((new_end, new_h)) = self.end_pose(k, id, true) else { return };
        let turn = roads::signed_deg(new_h - old_h);
        if (new_end - old_end).length() < 1e-4 && turn.abs() < 1e-3 {
            return;
        }
        let plans = {
            let Some(doc) = self.doc.as_ref() else { return };
            let ground = |q: DVec2| doc.ground(q);
            let locked = |_: DVec2| false;
            let mut plans = Vec::new();
            for &mate in mates {
                let Some((b0, b1, _, _)) = tips_of(doc, mate.0, mate.1) else { continue };
                let (at_end, tip) = if b1.pos.distance(old_end) <= b0.pos.distance(old_end) { (true, &b1) } else { (false, &b0) };
                if tip.pos.truncate().distance(old_end.truncate()) > AUTO_SIDE {
                    continue;
                }
                let way_out = if at_end { tip.heading } else { roads::norm_deg(tip.heading + 180.0) };
                let to = new_end.truncate() + roads::turn_cw(tip.pos.truncate() - old_end.truncate(), turn);
                if let Ok(p) = reshape::drag_end_aligned(doc, mate.0, mate.1, at_end, to, roads::norm_deg(way_out + turn), &ground, &locked) {
                    plans.push((p, mate, at_end, tip.pos.z + (new_end.z - old_end.z)));
                }
            }
            plans
        };
        for (p, mate, at_end, z) in plans {
            self.apply_plan(&p);
            if let Some(doc) = self.doc.as_mut() {
                crate::selection::touch_spline(&mut self.history, doc, mate.0, mate.1);
                reshape::set_end(doc, mate.0, mate.1, at_end, Some(z), None);
            }
        }
    }

    /// The parallel splines' ends that lie beside this end, with the height and grade they
    /// have now and whether they run the same way.
    pub(super) fn parallel_end_state(&self, k: TileKey, id: i64, at_end: bool) -> Vec<((TileKey, i64), bool, bool, f64, f64)> {
        let Some(doc) = self.doc.as_ref() else { return Vec::new() };
        let mut out = Vec::new();
        for mate in self.edit_mates(k, id) {
            let Some((their_end, same)) = self.parallel_end(k, id, at_end, mate) else { continue };
            let Some(s) = doc.spline(mate.0, mate.1) else { continue };
            let c = omsi_geometry::SplineCurve::from_map(s, tile_origin(mate.0));
            let (z, g) = if their_end { (c.end_point().z, c.slope_at(s.length) * 100.0) } else { (c.point_at(0.0).z, c.slope_at(0.0) * 100.0) };
            out.push((mate, their_end, same, z, g));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::tests::{add_spline, flat_map};

    fn curve(ed: &Editor, id: i64) -> omsi_geometry::SplineCurve {
        let d = ed.doc.as_ref().unwrap();
        let (k, s) = d.find_spline(id).unwrap();
        omsi_geometry::SplineCurve::from_map(s, tile_origin(k))
    }

    fn drag(ed: &mut Editor, assets: &mut Assets, lib: &Library, sp: (TileKey, i64), h: Handle, to: DVec3) {
        ed.hover_point(assets, lib, to);
        ed.drag = Drag::Reshape(sp.0, sp.1, h);
        ed.tick(assets, 0.016, true);
        ed.tick(assets, 0.0, false);
    }

    fn editor(doc: Document) -> (Editor, Assets, Library) {
        let mut ed = Editor::default();
        ed.open(doc);
        ed.set_tool(Tool::Select);
        ed.follow_ground = false;
        let assets = Assets::new(std::env::temp_dir().join("openmapper-no-omsi"), std::env::temp_dir().join("openmapper-no-content"));
        (ed, assets, Library::default())
    }

    /// A spline left unselected stays put. Selected together, the two move as one.
    #[test]
    fn only_the_selected_parallel_spline_follows() {
        let mut doc = flat_map(1);
        add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 40.0, 0, 0);
        add_spline(&mut doc, (0, 0), 2, 105.0, 100.0, 0.0, 40.0, 0, 0);
        let (mut ed, mut assets, lib) = editor(doc);
        ed.set_selection(vec![Sel::Spline((0, 0), 1)]);
        assert!(ed.edit_mates((0, 0), 1).is_empty());
        assert_eq!(ed.handles().len(), 3, "balls on the selected spline only");
        drag(&mut ed, &mut assets, &lib, ((0, 0), 1), Handle::End, DVec3::new(110.0, 136.0, 0.0));
        let b = curve(&ed, 2);
        assert!((b.end_point().truncate() - DVec2::new(105.0, 140.0)).length() < 1e-6, "{:?}", b.end_point());
        ed.undo();
        ed.set_selection(vec![Sel::Spline((0, 0), 1), Sel::Spline((0, 0), 2)]);
        assert!(ed.moves_as_one_spline());
        ed.set_spline_shape(&mut assets, (0, 0), 1, 50.0, 0.0);
        let b = curve(&ed, 2);
        assert!((b.end_point().truncate() - DVec2::new(105.0, 150.0)).length() < 0.2, "{:?}", b.end_point());
    }

    /// A move shortcut does not select or move a parallel spline that was left out.
    #[test]
    fn a_move_shortcut_leaves_an_unselected_parallel_spline() {
        let mut doc = flat_map(1);
        add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 40.0, 0, 0);
        add_spline(&mut doc, (0, 0), 2, 105.0, 100.0, 0.0, 40.0, 0, 0);
        let (mut ed, _, _) = editor(doc);
        ed.set_selection(vec![Sel::Spline((0, 0), 1)]);
        ed.move_selection_by(DVec2::new(10.0, 0.0));
        assert!(!ed.is_selected(Sel::Spline((0, 0), 2)));
        let b = curve(&ed, 2).point_at(0.0).truncate();
        assert!((b - DVec2::new(105.0, 100.0)).length() < 0.05, "{b:?}");
    }

    /// The carriageway under a flyover is parallel in plan and is left alone.
    #[test]
    fn a_spline_on_another_level_is_not_parallel() {
        let mut doc = flat_map(1);
        add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 40.0, 0, 0);
        doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.push(MapSpline { file: "Splines\\road.sli".into(), id: 2, pos: [105.0, 100.0, 12.0], heading: 0.0, length: 40.0, ..Default::default() });
        let (mut ed, _, _) = editor(doc);
        ed.set_selection(vec![Sel::Spline((0, 0), 1), Sel::Spline((0, 0), 2)]);
        assert!(ed.edit_mates((0, 0), 1).is_empty(), "a deck does not take the road under it");
    }

    /// A road and a pavement 5 m to its right, both selected: each shows its balls, and the
    /// road's end dragged round to the right brings the pavement's end round with it, the
    /// two arcs round one centre, 5 m apart all along; one undo puts both back.
    #[test]
    fn two_selected_splines_bend_together_by_one_ball() {
        let mut doc = flat_map(1);
        add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 40.0, 0, 0);
        add_spline(&mut doc, (0, 0), 2, 105.0, 100.0, 0.0, 40.0, 0, 0);
        let (mut ed, mut assets, lib) = editor(doc);
        ed.set_selection(vec![Sel::Spline((0, 0), 1), Sel::Spline((0, 0), 2)]);
        assert_eq!(ed.handles().len(), 6, "three balls on each");
        assert_eq!(ed.grip_followers((0, 0), 1, Handle::End), vec![(((0, 0), 2), Handle::End)]);
        drag(&mut ed, &mut assets, &lib, ((0, 0), 1), Handle::End, DVec3::new(110.0, 136.0, 0.0));
        let (a, b) = (curve(&ed, 1), curve(&ed, 2));
        // (the starts stay)
        assert!((a.point_at(0.0).truncate() - DVec2::new(100.0, 100.0)).length() < 1e-6);
        assert!((b.point_at(0.0).truncate() - DVec2::new(105.0, 100.0)).length() < 1e-6);
        // (the road's end went where it was dragged; the pavement is still 5 m to its right)
        assert!((a.end_point().truncate() - DVec2::new(110.0, 136.0)).length() < 0.05, "{:?}", a.end_point());
        let s = ed.doc.as_ref().unwrap().spline((0, 0), 1).unwrap().clone();
        let t = ed.doc.as_ref().unwrap().spline((0, 0), 2).unwrap().clone();
        assert!(s.radius != 0.0 && t.radius != 0.0, "both bent");
        assert!((s.radius.abs() - t.radius.abs() - 5.0).abs() < 0.05, "one centre, 5 m apart: {} {}", s.radius, t.radius);
        let he = roads::norm_deg(a.heading_at(a.length));
        assert!((b.end_point().truncate() - (a.end_point().truncate() + roads::right(he) * 5.0)).length() < 0.05, "{:?}", b.end_point());
        assert!(roads::signed_deg(b.heading_at(b.length) - he).abs() < 0.1);
        // (both stay selected, and one undo takes both back)
        assert_eq!(ed.selection().len(), 2);
        ed.undo();
        let (a, b) = (curve(&ed, 1), curve(&ed, 2));
        assert!((a.end_point().truncate() - DVec2::new(100.0, 140.0)).length() < 1e-6);
        assert!((b.end_point().truncate() - DVec2::new(105.0, 140.0)).length() < 1e-6);
    }

    /// The other carriageway runs the other way: the road's end goes with that one's start,
    /// which lies beside it.
    #[test]
    fn a_spline_running_back_follows_by_its_start() {
        let mut doc = flat_map(1);
        add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 40.0, 0, 0);
        doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.push(MapSpline { file: "Splines\\road.sli".into(), id: 2, pos: [93.0, 140.0, 0.0], heading: 180.0, length: 40.0, ..Default::default() });
        let (mut ed, mut assets, lib) = editor(doc);
        ed.set_selection(vec![Sel::Spline((0, 0), 1), Sel::Spline((0, 0), 2)]);
        assert_eq!(ed.grip_followers((0, 0), 1, Handle::End), vec![(((0, 0), 2), Handle::Start)]);
        drag(&mut ed, &mut assets, &lib, ((0, 0), 1), Handle::End, DVec3::new(100.0, 150.0, 0.0));
        let b = curve(&ed, 2);
        assert!((b.point_at(0.0).truncate() - DVec2::new(93.0, 150.0)).length() < 0.05, "{:?}", b.point_at(0.0));
        assert!((b.end_point().truncate() - DVec2::new(93.0, 100.0)).length() < 1e-6, "its far end stays");
    }

    /// Pieces of one road selected together are not dragged as if side by side: the ball at
    /// their joint is the dragged piece's, the next piece follows as a single road's does.
    #[test]
    fn the_next_piece_of_the_same_road_does_not_follow() {
        let mut doc = flat_map(1);
        add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 40.0, 0, 2);
        add_spline(&mut doc, (0, 0), 2, 100.0, 140.0, 0.0, 40.0, 1, 0);
        add_spline(&mut doc, (0, 0), 3, 100.0, 180.0, 0.0, 40.0, 0, 0);
        let (ed, _, _) = {
            let (mut ed, a, l) = editor(doc);
            ed.set_selection(vec![Sel::Spline((0, 0), 1), Sel::Spline((0, 0), 2), Sel::Spline((0, 0), 3)]);
            (ed, a, l)
        };
        assert!(ed.grip_followers((0, 0), 1, Handle::End).is_empty());
        assert!(ed.grip_followers((0, 0), 2, Handle::End).is_empty(), "the one ahead is not beside it");
    }
}
