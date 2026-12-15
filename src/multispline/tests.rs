use glam::DVec2;
use omsi_geometry::SplineCurve;
use omsi_map::MapSpline;

use super::align::{self, Params, Spacing};
use super::geom::{self, Way};
use super::*;
use crate::doc::{tile_origin, Document, Sel};
use crate::roads::{self, Seg};
use crate::selection::tests::{add_spline, flat_map};

fn row(file: &str, half: f64, gap: f64) -> Row {
    Row { file: file.into(), half, gap, mirror: false, reverse: false }
}

/// The nearest distance from `p` to the curve.
fn distance_to(c: &SplineCurve, p: DVec2) -> f64 {
    (0..=2000).map(|j| (c.point_at(c.length * j as f64 / 2000.0).truncate() - p).length()).fold(f64::MAX, f64::min)
}

fn curve(doc: &Document, id: i64) -> SplineCurve {
    let (k, s) = doc.find_spline(id).unwrap();
    SplineCurve::from_map(s, tile_origin(k))
}

#[test]
fn rows_lie_by_their_edges_or_centre_lines() {
    // a pavement 2 m wide, a road 7 m, a tram track 3 m, 0.5 m apart edge to edge
    let mut l = Layout { rows: vec![row("walk", 1.0, 0.0), row("road", 3.5, 0.5), row("tram", 1.5, 0.5)], ..Default::default() };
    assert!((l.width() - 13.0).abs() < 1e-9);
    // the middle of the whole set is drawn: from -6.5 to 6.5
    let o = l.offsets();
    assert!((o[0] + 5.5).abs() < 1e-9 && (o[1] + 0.5).abs() < 1e-9 && (o[2] - 5.0).abs() < 1e-9, "{o:?}");
    // the road's centre line drawn
    l.guide = Guide::Row(1);
    let o = l.offsets();
    assert!((o[0] + 5.0).abs() < 1e-9 && o[1].abs() < 1e-9 && (o[2] - 5.5).abs() < 1e-9, "{o:?}");
    // between centre lines
    l.between = Between::Centres;
    l.set_all_gaps(4.0);
    let o = l.offsets();
    assert!((o[0] + 4.0).abs() < 1e-9 && (o[2] - 4.0).abs() < 1e-9, "{o:?}");
    // a row taken away: the guide goes back to the middle
    l.rows.truncate(1);
    l.fix_guide();
    assert_eq!(l.guide, Guide::Middle);
}

#[test]
fn a_total_width_is_spread_over_equal_gaps() {
    let mut l = Layout { rows: vec![row("a", 1.0, 0.0), row("b", 2.0, 9.0), row("c", 1.0, 0.0)], ..Default::default() };
    l.spread(14.0).unwrap();
    assert!((l.width() - 14.0).abs() < 1e-9);
    assert!((l.rows[1].gap - 3.0).abs() < 1e-9 && (l.rows[2].gap - 3.0).abs() < 1e-9);
    // narrower than the rows themselves
    assert!(l.spread(5.0).is_err());
    l.between = Between::Centres;
    l.spread(10.0).unwrap();
    assert!((l.offsets()[2] - l.offsets()[0] - 10.0).abs() < 1e-9);
}

#[test]
fn a_parallel_arc_keeps_its_centre() {
    let a = roads::arc_to(DVec2::new(10.0, 10.0), 0.0, DVec2::new(60.0, 80.0)).unwrap();
    assert!(a.radius > 0.0, "a right turn");
    for off in [-6.0, -2.5, 3.0, 8.0] {
        let b = geom::offset(&a, off).unwrap();
        assert!((b.radius - (a.radius - off)).abs() < 1e-9);
        // every point of it `off` from the original, on the side asked
        for i in 0..=20 {
            let p = b.point(b.length * i as f64 / 20.0);
            assert!((distance_to(&a.curve(), p) - off.abs()).abs() < 0.02, "{off}: {}", distance_to(&a.curve(), p));
        }
        // the two end together, the same way round
        assert!((roads::signed_deg(b.end_heading() - a.end_heading())).abs() < 1e-6);
        let side = (b.end() - a.end()).dot(roads::right(a.end_heading()));
        assert!((side - off).abs() < 1e-6, "{side}");
    }
    // past the centre on the inner side: refused
    assert!(geom::offset(&a, a.radius + 0.5).is_none());
    assert!(geom::offset(&a, a.radius - 0.5).is_none(), "tighter than the smallest radius");
    // a straight is moved, its length kept
    let s = Seg { start: DVec2::ZERO, heading: 90.0, length: 30.0, radius: 0.0 };
    let m = geom::offset(&s, 2.0).unwrap();
    assert!((m.start - DVec2::new(0.0, -2.0)).length() < 1e-9 && m.length == 30.0);
}

#[test]
fn reversed_pieces_run_back_over_the_same_line() {
    let a = roads::arc_to(DVec2::ZERO, 0.0, DVec2::new(30.0, 50.0)).unwrap();
    let b = roads::arc_to(a.end(), a.end_heading(), DVec2::new(20.0, 120.0)).unwrap();
    let r = geom::reverse_all(&[a, b]);
    assert!((r[0].start - b.end()).length() < 1e-9 && (r[1].end() - a.start).length() < 1e-9);
    assert!((r[0].end() - r[1].start).length() < 1e-9);
}

/// A way of a straight and a right bend: measured along and beside, and cut into pieces.
#[test]
fn a_way_is_measured_along_and_beside() {
    let st = Seg { start: DVec2::new(100.0, 100.0), heading: 0.0, length: 50.0, radius: 0.0 };
    let bend = roads::arc_to(st.end(), 0.0, DVec2::new(140.0, 180.0)).unwrap();
    let way = Way::new(vec![st.curve(), bend.curve()]).unwrap();
    let total = 50.0 + bend.length;
    assert!((way.length() - total).abs() < 1e-9);
    // a point 3 m right of the straight
    let (s, lat) = way.project(DVec2::new(103.0, 120.0));
    assert!((s - 20.0).abs() < 1e-6 && (lat - 3.0).abs() < 1e-6, "{s} {lat}");
    // and one 4 m left of the bend, half way round it
    let mid = bend.point(bend.length / 2.0) - roads::right(bend.heading_at(bend.length / 2.0)) * 4.0;
    let (s, lat) = way.project(mid);
    assert!((s - (50.0 + bend.length / 2.0)).abs() < 1e-6 && (lat + 4.0).abs() < 1e-6, "{s} {lat}");
    // before the start and past the end: straight on
    let (s, lat) = way.project(DVec2::new(98.0, 90.0));
    assert!((s + 10.0).abs() < 1e-6 && (lat + 2.0).abs() < 1e-6, "{s} {lat}");
    let e = way.at(total + 10.0);
    assert!((e.pos - (bend.end() + roads::dir(bend.end_heading()) * 10.0)).length() < 1e-6);
    // the stretch cut where the splines meet and every 50 m beyond the start
    let parts = way.stretch(-60.0, total);
    let lengths: Vec<f64> = parts.iter().map(|p| p.0.length).collect();
    assert_eq!(parts.len(), 4, "{lengths:?}");
    assert!((lengths[0] - 50.0).abs() < 1e-9 && (lengths[1] - 10.0).abs() < 1e-9 && (lengths[2] - 50.0).abs() < 1e-9);
    for w in parts.windows(2) {
        assert!((w[0].0.end() - w[1].0.start).length() < 1e-6, "the pieces meet");
    }
    assert!((parts[3].0.end() - bend.end()).length() < 1e-6);
}

#[test]
fn chains_are_put_at_steps_or_equal_gaps() {
    let params = |spacing, between| Params { spacing, step: 2.0, between, heights: true };
    // two on the right, one on the left; the road between them 7 m wide, each 1 m half wide
    let now = [6.0, 13.0, -9.0];
    let halves = [1.0, 1.0, 1.0];
    let keep = align::targets(&now, &halves, 3.5, &params(Spacing::Keep, Between::Edges)).unwrap();
    assert_eq!(keep, now.to_vec());
    let step = align::targets(&now, &halves, 3.5, &params(Spacing::Step, Between::Edges)).unwrap();
    // 3.5 + 2 + 1 = 6.5, then 6.5 + 1 + 2 + 1 = 10.5; left 6.5
    assert!((step[0] - 6.5).abs() < 1e-9 && (step[1] - 10.5).abs() < 1e-9 && (step[2] + 6.5).abs() < 1e-9, "{step:?}");
    let step = align::targets(&now, &halves, 3.5, &params(Spacing::Step, Between::Centres)).unwrap();
    assert!((step[0] - 2.0).abs() < 1e-9 && (step[1] - 4.0).abs() < 1e-9 && (step[2] + 2.0).abs() < 1e-9, "{step:?}");
    // the farthest stays: 13 on the right, the one between at an equal gap
    let eq = align::targets(&now, &halves, 3.5, &params(Spacing::Equal, Between::Edges)).unwrap();
    // free: 13 - 3.5 - 1 - 2 = 6.5 over two gaps of 3.25
    assert!((eq[1] - 13.0).abs() < 1e-9 && (eq[0] - (3.5 + 3.25 + 1.0)).abs() < 1e-9 && (eq[2] + 9.0).abs() < 1e-9, "{eq:?}");
    let eq = align::targets(&now, &halves, 3.5, &params(Spacing::Equal, Between::Centres)).unwrap();
    assert!((eq[0] - 6.5).abs() < 1e-9, "{eq:?}");
    // no room
    assert!(align::targets(&[4.0, 5.0], &[1.0, 1.0], 3.5, &params(Spacing::Equal, Between::Edges)).is_err());
}

/// A road of a straight and a bend, a footway drawn by hand beside it (two straights, roughly
/// 5 m off), another running back the other way on its left, linked to a spline beyond.
fn hand_drawn() -> Document {
    let mut doc = flat_map(2);
    add_spline(&mut doc, (0, 0), 1, 100.0, 100.0, 0.0, 60.0, 0, 2);
    let st = Seg { start: DVec2::new(100.0, 100.0), heading: 0.0, length: 60.0, radius: 0.0 };
    let bend = roads::arc_to(st.end(), 0.0, DVec2::new(150.0, 190.0)).unwrap();
    doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.push(MapSpline { file: "Splines\\road.sli".into(), id: 2, prev_id: 1, pos: [160.0 - 60.0, 160.0, 0.0], heading: 0.0, length: bend.length, radius: bend.radius, ..Default::default() });
    // the footway on the right: 5.6 m off along the straight from 10 m on, then round the
    // bend's first 25 m a degree askew
    let t = doc.tiles.get_mut(&(0, 0)).unwrap();
    t.tile.splines.push(MapSpline { file: "Splines\\walk.sli".into(), id: 10, next_id: 11, pos: [105.6, 110.0, 0.0], heading: 0.0, length: 50.0, ..Default::default() });
    let on = geom::offset(&bend.piece(0.0, 25.0), 5.6).unwrap();
    t.tile.splines.push(MapSpline { file: "Splines\\walk.sli".into(), id: 11, prev_id: 10, pos: [on.start.x, on.start.y, 0.0], heading: on.heading + 1.0, length: on.length, radius: on.radius, ..Default::default() });
    // on the left, running south, and a spline beyond its end that is not selected
    t.tile.splines.push(MapSpline { file: "Splines\\walk.sli".into(), id: 20, next_id: 21, pos: [94.0, 150.0, 0.0], heading: 181.0, length: 45.0, ..Default::default() });
    t.tile.splines.push(MapSpline { file: "Splines\\walk.sli".into(), id: 21, prev_id: 20, pos: [94.0 - 45.0 * 1f64.to_radians().sin(), 150.0 - 45.0 * 1f64.to_radians().cos(), 0.0], heading: 181.0, length: 10.0, ..Default::default() });
    doc
}

fn sels(ids: &[i64]) -> Vec<Sel> {
    ids.iter().map(|id| Sel::Spline((0, 0), *id)).collect()
}

#[test]
fn hand_drawn_splines_are_made_parallel_to_the_reference() {
    let mut doc = hand_drawn();
    let half = |f: &str| if f.contains("road") { 3.5 } else { 1.0 };
    let p = Params { spacing: Spacing::Step, step: 1.0, between: Between::Edges, heights: true };
    let plan = align::plan(&doc, &sels(&[1, 2, 10, 11, 20]), ((0, 0), 1), &half, &p).unwrap();
    assert_eq!(plan.len(), 2);
    // both 3.5 + 1 + 1 = 5.5 from the road's centre line, on their own sides
    let right = plan.iter().find(|m| m.old[0].1 == 10).unwrap();
    let left = plan.iter().find(|m| m.old.iter().any(|o| o.1 == 20)).unwrap();
    assert!((right.offset - 5.5).abs() < 1e-9 && (left.offset + 5.5).abs() < 1e-9);
    for m in &plan {
        let made = align::apply(&mut doc, m).unwrap();
        let road = [curve(&doc, 1), curve(&doc, 2)];
        for (k, id) in &made {
            let s = doc.spline(*k, *id).unwrap();
            assert!(s.file.contains("walk"));
            let c = SplineCurve::from_map(s, tile_origin(*k));
            for i in 0..=10 {
                let q = c.point_at(c.length * i as f64 / 10.0).truncate();
                let d = road.iter().map(|r| distance_to(r, q)).fold(f64::MAX, f64::min);
                assert!((d - 5.5).abs() < 0.03, "spline {id}: {d}");
            }
        }
        // the pieces meet and are linked one to the next
        for w in made.windows(2) {
            let (a, b) = (curve(&doc, w[0].1), curve(&doc, w[1].1));
            assert!((a.end_point() - b.point_at(0.0)).length() < 1e-6);
            assert_eq!(doc.spline(w[0].0, w[0].1).unwrap().next_id, w[1].1);
            assert_eq!(doc.spline(w[1].0, w[1].1).unwrap().prev_id, w[0].1);
        }
    }
    // the right one runs north as it did, over the stretch it ran beside; its first spline
    // keeps its IDCode
    let r = curve(&doc, 10);
    assert!(roads::signed_deg(r.heading_deg).abs() < 1.0);
    assert!((r.point_at(0.0).y - 110.0).abs() < 0.5, "{:?}", r.point_at(0.0));
    // the left one still runs south, and the spline beyond it is still linked to its end
    let l = curve(&doc, 20);
    assert!((roads::norm_deg(l.heading_deg) - 180.0).abs() < 1.0, "{}", l.heading_deg);
    let beyond = doc.spline((0, 0), 21).unwrap();
    let last = doc.find_spline(beyond.prev_id).unwrap();
    assert_eq!(last.1.next_id, 21);
    let end = SplineCurve::from_map(last.1, tile_origin(last.0)).end_point();
    assert!((end.x - (100.0 - 5.5)).abs() < 1e-6, "{end:?}");
}

#[test]
fn each_keeps_its_distance_and_height_unless_told() {
    let mut doc = hand_drawn();
    // the right footway lies 0.15 m above the road
    for s in doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.iter_mut().filter(|s| s.id == 10 || s.id == 11) {
        s.pos[2] = 0.15;
    }
    let half = |_: &str| 1.0;
    let p = Params { spacing: Spacing::Keep, step: 1.0, between: Between::Edges, heights: false };
    let plan = align::plan(&doc, &sels(&[1, 2, 10, 11]), ((0, 0), 1), &half, &p).unwrap();
    assert_eq!(plan.len(), 1);
    // on average about where it was
    assert!((plan[0].offset - 5.6).abs() < 0.3, "{}", plan[0].offset);
    align::apply(&mut doc, &plan[0]).unwrap();
    assert!((curve(&doc, 10).point_at(5.0).z - 0.15).abs() < 1e-6);
    // the reference alone is no work
    assert!(align::plan(&doc, &sels(&[1, 2]), ((0, 0), 1), &half, &p).is_err());
}

#[test]
fn a_banked_climbing_reference_carries_its_heights_out() {
    let mut doc = flat_map(1);
    doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.push(MapSpline { file: "r".into(), id: 1, pos: [100.0, 100.0, 10.0], heading: 0.0, length: 80.0, radius: 120.0, grad_start: 4.0, grad_end: 4.0, delta_h: Some(3.2), is_h: true, cant_start: 5.0, cant_end: 5.0, ..Default::default() });
    add_spline(&mut doc, (0, 0), 2, 96.0, 100.0, 0.0, 70.0, 0, 0);
    let half = |_: &str| 1.0;
    let plan = align::plan(&doc, &sels(&[1, 2]), ((0, 0), 1), &half, &Params::default()).unwrap();
    align::apply(&mut doc, &plan[0]).unwrap();
    let road = curve(&doc, 1);
    let new = curve(&doc, 2);
    let off = plan[0].offset;
    assert!(off < 0.0, "on the left: {off}");
    // at every point the height of the road's banked plane carried out to it
    let way = Way::new(vec![road.clone()]).unwrap();
    for i in 0..=10 {
        let q = new.point_at(new.length * i as f64 / 10.0);
        let (s, lat) = way.project(q.truncate());
        assert!((lat - off).abs() < 0.02, "{lat} {off}");
        let want = road.point_at(s).z - lat * 5.0 / 100.0;
        assert!((q.z - want).abs() < 0.02, "{s}: {} {want}", q.z);
    }
    assert_eq!(doc.spline((0, 0), 2).unwrap().cant_start, 5.0);
}

#[test]
fn layouts_are_kept_by_name() {
    let mut saved = Saved::default();
    saved.put(Layout { name: "Avenue".into(), rows: vec![row("a", 1.0, 0.0)], ..Default::default() });
    saved.put(Layout { name: "boulevard".into(), ..Default::default() });
    saved.put(Layout { name: "avenue".into(), rows: vec![row("b", 1.0, 0.0), row("c", 2.0, 1.0)], ..Default::default() });
    assert_eq!(saved.layouts.len(), 2);
    assert_eq!(saved.layouts[0].rows.len(), 2, "the same name in place of the old");
    let dir = std::env::temp_dir().join(format!("openmapper-sets-{}", std::process::id()));
    saved.save(&dir).unwrap();
    let back = Saved::load(&dir);
    assert_eq!(back.layouts, saved.layouts);
    saved.remove("AVENUE");
    assert_eq!(saved.layouts.len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
