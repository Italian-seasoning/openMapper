//! The whole design, stage by stage: topology → streets → cross-sections → junctions →
//! alignment → paths → checks → street furniture. Pure: the same input gives the same design.

use serde::{Deserialize, Serialize};

use crate::align::{self, Fit};
use crate::check::{self, Issue};
use crate::geom::{self, Frame, Seg, V2};
use crate::input::Input;
use crate::junction::{self, EndAt, Layout};
use crate::props::{self, Prop};
use crate::section::{self, Section};
use crate::streets::{self, StreetNet};
use crate::topo::{self, Kind};

/// A street as it is to be laid.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DStreet {
    /// Index into [`Design::net`]'s streets.
    pub street: usize,
    /// The axis: straights and arcs, tangent-continuous, from the start end to the other.
    pub segs: Vec<Seg>,
    pub section: Section,
    pub ends: [EndAt; 2],
}

/// A footpath as it is to be laid: cut back to the sidewalks' outer edges where it meets a
/// road, never across a roadway.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DPath {
    pub pts: Vec<V2>,
    pub kind: Kind,
    pub width: f64,
    pub layer: i8,
    pub bridge: bool,
    pub tunnel: bool,
    pub way: i64,
}

/// A zebra crossing on a street away from its junctions.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Zebra {
    pub street: usize,
    /// Metres along the street's laid axis.
    pub along: f64,
    pub at: V2,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Design {
    pub net: StreetNet,
    pub sections: Vec<Section>,
    pub layout: Layout,
    /// The streets laid (not those absorbed into junctions, not rings' pieces).
    pub streets: Vec<DStreet>,
    pub paths: Vec<DPath>,
    pub zebras: Vec<Zebra>,
    pub props: Vec<Prop>,
    pub issues: Vec<Issue>,
    pub notes: Vec<String>,
    /// Each laid street's height above the ground along it, in step with `streets`: (m along
    /// its axis, m above the ground) every few metres; empty where it lies on the ground. A
    /// bridge stands [`DECK`] m up for each level, its approaches ramp up to it.
    #[serde(default)]
    pub lifts: Vec<Vec<(f64, f64)>>,
}

/// Options of a run.
#[derive(Clone, Debug)]
pub struct Options {
    pub paths: bool,
    pub props: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { paths: true, props: true }
    }
}

/// The design of the roads OSM has in `input`.
pub fn design(input: &Input, opt: &Options) -> Design {
    let g = topo::build(input);
    let net = streets::build(&g, input);
    let (sections, corridor_notes) = section::sections_noted(&net, input);
    let layout = junction::layout(&net, &sections, input);
    let mut d = Design { net, sections, layout, ..Default::default() };
    d.notes.extend(corridor_notes);
    let (streets, notes) = fit_streets(&d);
    d.streets = streets;
    d.notes.extend(notes);
    if opt.paths {
        d.paths = cut_paths(&d);
    }
    d.lifts = lifts(&d);
    d.zebras = zebras(&d, input);
    d.issues = check::check(&d);
    if opt.props {
        d.props = props::street_props(&d, input);
        // (nothing stands under or beside a road off the ground: it would float or be buried)
        let off: Vec<(usize, &Vec<(f64, f64)>)> = d.streets.iter().zip(&d.lifts).filter(|(_, l)| !l.is_empty()).map(|(s, l)| (s.street, l)).collect();
        d.props.retain(|p| match p.street {
            Some((si, along)) => off.iter().filter(|(s, _)| *s == si).all(|(_, l)| lift_at(l, along).abs() < 0.5),
            None => true,
        });
    }
    d.notes.extend(d.layout.notes.iter().cloned());
    d
}

/// The frame the street `si` has at its end `at_end` (heading along the street from → to),
/// None where that end is free.
fn end_frame(d: &Design, si: usize, at_end: bool) -> Option<Frame> {
    let s = &d.net.streets[si];
    match d.layout.ends[si][at_end as usize] {
        EndAt::Junction { junction, arm } => {
            let j = &d.layout.junctions[junction];
            let f = j.arms[arm].end_frame(j.centre);
            // (the arm points out of the junction: the street's start leaves along it, its end
            // arrives against it)
            Some(if at_end { f.reversed() } else { f })
        }
        EndAt::Joined { street, at_end: other_end } => {
            // both streets share the node's point and the mean of their headings there
            let node = if at_end { s.to } else { s.from };
            let at = d.net.nodes[node].at;
            // (each "out of" heading points away from its street's body through the node)
            let mine = geom::end_heading(&s.axis, at_end, 12.0);
            let o = &d.net.streets[street];
            let theirs = geom::end_heading(&o.axis, other_end, 12.0);
            // the heading going through the node out of this street into the other
            let through = geom::norm_deg(mine + geom::turn(mine, theirs + 180.0) * 0.5);
            // (this street arrives with it at its end; at its start it leaves the other way)
            Some(Frame::new(at, if at_end { through } else { through + 180.0 }))
        }
        EndAt::DeadEnd | EndAt::MapEdge => None,
    }
}

fn fit_streets(d: &Design) -> (Vec<DStreet>, Vec<String>) {
    let mut out = Vec::new();
    let mut notes = Vec::new();
    for (si, s) in d.net.streets.iter().enumerate() {
        if s.ring.is_some() || d.layout.absorbed.contains(&si) || s.axis.len() < 2 {
            continue;
        }
        let sec = &d.sections[si];
        let (a, b) = (end_frame(d, si, false), end_frame(d, si, true));
        // the line between the frames: OSM's axis with its ends put on the frames' points
        let mut line = s.axis.clone();
        if let Some(f) = a {
            line[0] = f.at;
        }
        if let Some(f) = b {
            let n = line.len();
            line[n - 1] = f.at;
        }
        let fit = Fit::for_class(s.kind.class(), sec.roadway_width());
        let segs = match align::fit_checked(&line, a, b, fit) {
            Ok(segs) => segs,
            Err(r) => {
                let at = line[line.len() / 2];
                match r.problem {
                    // (its ends the wrong way round: a street that cannot be laid between them)
                    // (laid as the straight between them rather than left out: a road a little
                    // off its arms is better than a hole between two junctions)
                    align::Problem::EndBehindStart => {
                        let (p0, p1) = (line[0], line[line.len() - 1]);
                        if (p1 - p0).length() < 2.0 {
                            notes.push(format!("street {si} at ({:.0}, {:.0}): its ends lie the wrong way round, left out", at.x, at.y));
                            continue;
                        }
                        notes.push(format!("street {si} at ({:.0}, {:.0}): its ends lie the wrong way round, laid straight between them", at.x, at.y));
                        align::fit(&[p0, p1], None, None, fit)
                    }
                    align::Problem::EndHeadingMissed { by } | align::Problem::StartHeadingMissed { by } => {
                        notes.push(format!("street {si} at ({:.0}, {:.0}): meets its arm {by:.0}° off", at.x, at.y));
                        r.segs
                    }
                }
            }
        };
        if segs.is_empty() {
            continue;
        }
        out.push(DStreet { street: si, segs, section: sec.clone(), ends: d.layout.ends[si] });
    }
    (out, notes)
}

/// The footpaths, each cut where it runs onto a street's band (roadway and sidewalks) or a
/// junction's outline. A cut end goes on [`TUCK`] m past the band's edge, under the sidewalk,
/// so the path meets it with no gap; a free end that stops just short of a band is brought on
/// to it. Crossings are left out (they are zebras), and so are footways that only run along a
/// street within its sidewalk (the street's own sidewalk is laid). Where two paths' ends meet
/// at an angle each goes on far enough past the point to fill the corner's outside. Pieces
/// shorter than 2 m are dropped.
fn cut_paths(d: &Design) -> Vec<DPath> {
    // (the paved areas of each level: a path is cut only by the roads at its own level)
    let level = |layer: i8, bridge: bool, tunnel: bool| -> i8 {
        if bridge {
            layer.max(1)
        } else if tunnel {
            layer.min(-1)
        } else {
            layer
        }
    };
    let mut keeps: std::collections::BTreeMap<i8, props::Keepout> = Default::default();
    // (the roadways and junctions alone: a path's end tucked under a sidewalk stays off them)
    let mut roads = Paved::default();
    // (each street's axis, its band's half widths and box, by level: for the sidewalk test)
    let mut axes: Vec<(i8, Vec<V2>, [f64; 2], geom::Bbox)> = Vec::new();
    for st in &d.streets {
        let s = &d.net.streets[st.street];
        let pts = geom::chain_points(&st.segs, 2.0);
        let (h0, h1) = (st.section.half_width(0), st.section.half_width(1));
        let lv = level(s.layer, s.bridge, s.tunnel);
        keeps.entry(lv).or_insert_with(props::Keepout::new).add(geom::band(&pts, h0, h1));
        let median = if matches!(st.section.median, section::Median::Grass | section::Median::Kerbed) { st.section.median_width.max(0.0) * 0.5 } else { 0.0 };
        roads.add_road(lv, check::axis_points(&st.segs), [st.section.kerb_offset(0), st.section.kerb_offset(1)], median);
        let b = geom::Bbox::of(&pts).grow(h0.max(h1) + SIDEWALK_REACH);
        axes.push((lv, pts, [h0, h1], b));
    }
    // (a junction lies at every level its arms come in at)
    for j in &d.layout.junctions {
        let mut ls: Vec<i8> = j.arms.iter().map(|a| {
            let s = &d.net.streets[a.street];
            level(s.layer, s.bridge, s.tunnel)
        }).collect();
        ls.sort();
        ls.dedup();
        if ls.is_empty() {
            ls.push(0);
        }
        for l in ls {
            keeps.entry(l).or_insert_with(props::Keepout::new).add(j.outline.clone());
            roads.add_area(l, j.outline.clone());
        }
    }
    let mut out = Vec::new();
    for (pi, p) in d.net.paths.iter().enumerate().filter(|(_, p)| !p.crossing) {
        let width = path_width(p.kind);
        let lv = level(p.layer, p.bridge, p.tunnel);
        let keep = keeps.get(&lv);
        let blocked = |q: V2| keep.is_some_and(|k| k.blocked(q, 0.0)) || roads.depth(lv, q) > 0.0;
        // (a tucked end may go a little way under a roadway with no sidewalk, no farther)
        let on_road = |q: V2| roads.depth(lv, q) > ROAD_TUCK;
        // (how far past `from` along the path, `sign` +1 on, -1 back, it may go: up to TUCK,
        // not on to a roadway or a junction)
        let tuck = |from: f64, sign: f64| -> f64 {
            let mut t = 0.0;
            while t < TUCK - 1e-9 {
                let next = (t + 0.1).min(TUCK);
                if on_road(geom::point_at(&p.pts, from + sign * next).0) {
                    break;
                }
                t = next;
            }
            t
        };
        let total = geom::length(&p.pts);
        if total < 0.5 {
            continue;
        }
        // the stretches outside the paved areas, their ends found to a centimetre
        let n = (total / 0.5).ceil().max(1.0) as usize;
        let at = |k: usize| total * k as f64 / n as f64;
        let edge = |mut lo: f64, mut hi: f64| -> f64 {
            // (lo free, hi blocked, or the other way round: the switch between them)
            let lo_free = !blocked(geom::point_at(&p.pts, lo).0);
            for _ in 0..12 {
                let mid = (lo + hi) * 0.5;
                if !blocked(geom::point_at(&p.pts, mid).0) == lo_free { lo = mid } else { hi = mid }
            }
            (lo + hi) * 0.5
        };
        let mut runs: Vec<(f64, f64, bool, bool)> = Vec::new();
        let mut start: Option<(f64, bool)> = None;
        for k in 0..=n {
            let free = !blocked(geom::point_at(&p.pts, at(k)).0);
            match (free, start) {
                (true, None) => start = Some(if k == 0 { (0.0, false) } else { (edge(at(k - 1), at(k)), true) }),
                (false, Some((a, cut))) => {
                    runs.push((a, edge(at(k - 1), at(k)), cut, true));
                    start = None;
                }
                _ => {}
            }
        }
        if let Some((a, cut)) = start {
            runs.push((a, total, cut, false));
        }
        for (a, b, cut_a, cut_b) in runs {
            // (cut ends go on under the band's edge)
            let (a2, b2) = (if cut_a { (a - tuck(a, -1.0)).max(0.0) } else { a }, if cut_b { (b + tuck(b, 1.0)).min(total) } else { b });
            let mut r = geom::sub(&p.pts, a2, b2);
            if r.len() < 2 || b - a < 2.0 {
                continue;
            }
            // (a free end stopping just short of a band: brought on to it)
            for at_end in [false, true] {
                if (at_end && cut_b) || (!at_end && cut_a) {
                    continue;
                }
                let tip = if at_end { r[r.len() - 1] } else { r[0] };
                // (an end on another path is a join, not a free end)
                if d.net.paths.iter().enumerate().any(|(oi, o)| oi != pi && !o.crossing && geom::dist_to_line(&o.pts, tip) < 0.5) {
                    continue;
                }
                let dir = geom::dir(geom::end_heading(&r, at_end, 3.0));
                if let Some(reach) = (1..=(REACH_GAP / 0.1) as usize).map(|i| i as f64 * 0.1).find(|s| blocked(tip + dir * *s)) {
                    // (on to the band's edge, then under the sidewalk while off the roadway)
                    let mut s = reach;
                    while s + 0.1 <= reach + TUCK && !on_road(tip + dir * (s + 0.1)) {
                        s += 0.1;
                    }
                    if (0..=(s / 0.1).ceil() as usize).all(|k| !on_road(tip + dir * (k as f64 * 0.1).min(s))) {
                        let q = tip + dir * s;
                        if at_end { r.push(q) } else { r.insert(0, q) }
                    }
                }
            }
            if sidewalk_like(&r, lv, &axes) {
                continue;
            }
            out.push(DPath { pts: r, kind: p.kind, width, layer: p.layer, bridge: p.bridge, tunnel: p.tunnel, way: p.way });
        }
    }
    // (a corner filled only where it stays off the roadways and junctions)
    let clear = |p: &DPath, a: V2, b: V2| -> bool {
        let lv = level(p.layer, p.bridge, p.tunnel);
        let n = ((b - a).length() / 0.1).ceil().max(1.0) as usize;
        (0..=n).all(|k| roads.depth(lv, a + (b - a) * (k as f64 / n as f64)) <= ROAD_TUCK)
    };
    fill_corners(&mut out, clear);
    out
}

/// How far a path cut at a street's band goes on past its edge, under the sidewalk (m).
const TUCK: f64 = 0.6;
/// How far at most it goes under a roadway or a junction's paving (m; the checks allow 0.2).
const ROAD_TUCK: f64 = 0.12;

/// The roadways (kerb to kerb, each axis piece a strip square across it, as the checks see
/// them) and the junctions' outlines of each level: how deep a point lies in them.
#[derive(Default)]
struct Paved {
    roads: Vec<(i8, Vec<V2>, [f64; 2], f64, geom::Bbox)>,
    areas: Vec<(i8, Vec<V2>, geom::Bbox)>,
}

impl Paved {
    fn add_road(&mut self, lv: i8, pts: Vec<V2>, kerb: [f64; 2], median: f64) {
        if pts.len() >= 2 {
            let b = geom::Bbox::of(&pts).grow(kerb[0].max(kerb[1]) + 1.0);
            self.roads.push((lv, pts, kerb, median, b));
        }
    }

    fn add_area(&mut self, lv: i8, ring: Vec<V2>) {
        if ring.len() >= 3 {
            let b = geom::Bbox::of(&ring);
            self.areas.push((lv, ring, b));
        }
    }

    /// How far inside the deepest paved area of level `lv` `q` lies (m; below 0 outside).
    fn depth(&self, lv: i8, q: V2) -> f64 {
        let mut best = f64::NEG_INFINITY;
        for (l, pts, kerb, median, b) in &self.roads {
            if *l != lv || !b.contains(q) {
                continue;
            }
            for w in pts.windows(2) {
                let ab = w[1] - w[0];
                let len = ab.length();
                if len < 1e-9 {
                    continue;
                }
                let t = (q - w[0]).dot(ab) / (len * len);
                if !(0.0..=1.0).contains(&t) {
                    continue;
                }
                let left = ab.perp_dot(q - w[0]) / len;
                let k = if left >= 0.0 { kerb[0] } else { kerb[1] };
                best = best.max((k - left.abs()).min(left.abs() - median));
            }
        }
        for (l, ring, b) in &self.areas {
            if *l != lv || !b.grow(1.0).contains(q) {
                continue;
            }
            let edge = (0..ring.len()).map(|k| geom::dist_to_segment(q, ring[k], ring[(k + 1) % ring.len()])).fold(f64::INFINITY, f64::min);
            best = best.max(if geom::inside(ring, q) { edge } else { -edge });
        }
        best
    }
}
/// The widest gap between a path's free end and a street's band that is closed (m).
const REACH_GAP: f64 = 2.5;
/// How far past a street's band a footway along it still counts as its sidewalk (m).
const SIDEWALK_REACH: f64 = 2.5;

/// A path's width (m) by its kind: a park path 1.5, a footway 2, a cycleway 2.5, a
/// pedestrian street 4.
pub fn path_width(kind: Kind) -> f64 {
    match kind {
        Kind::Pedestrian => 4.0,
        Kind::Cycleway => 2.5,
        Kind::Steps => 2.0,
        Kind::Path => 1.5,
        _ => 2.0,
    }
}

/// Does the path run along a street of its level within the street's sidewalk (no farther than
/// [`SIDEWALK_REACH`] past the band's edge, within 25° of its direction) for most of its length?
fn sidewalk_like(pts: &[V2], lv: i8, axes: &[(i8, Vec<V2>, [f64; 2], geom::Bbox)]) -> bool {
    let total = geom::length(pts);
    let n = (total / 2.0).ceil().max(2.0) as usize;
    let mut along = 0;
    for k in 0..=n {
        let (q, d) = geom::point_at(pts, total * k as f64 / n as f64);
        let hit = axes.iter().filter(|(l, _, _, b)| *l == lv && b.contains(q)).any(|(_, line, hw, _)| {
            let (s, off) = geom::project(line, q);
            if off.abs() > hw[(off > 0.0) as usize] + SIDEWALK_REACH {
                return false;
            }
            let (_, sd) = geom::point_at(line, s);
            sd.dot(d).abs() > 25f64.to_radians().cos()
        });
        along += hit as usize;
    }
    along as f64 >= 0.6 * (n + 1) as f64
}

/// Where exactly two paths' ends meet at an angle, each goes on along its own way by half its
/// width × tan(half the turn), so the corner's outside is paved (the inside overlaps, under
/// the wider path).
fn fill_corners(paths: &mut [DPath], clear: impl Fn(&DPath, V2, V2) -> bool) {
    let mut ends: Vec<(V2, usize, bool)> = Vec::new();
    for (i, p) in paths.iter().enumerate() {
        ends.push((p.pts[0], i, false));
        ends.push((p.pts[p.pts.len() - 1], i, true));
    }
    let mut grow: Vec<(usize, bool, f64)> = Vec::new();
    for (k, &(q, i, e)) in ends.iter().enumerate() {
        let near: Vec<usize> = ends.iter().enumerate().filter(|(m, o)| *m != k && (o.0 - q).length() < 0.05).map(|(m, _)| m).collect();
        // (three or more ends at one point: each goes on half its width past it, so the
        // ends together pave the middle)
        // (a path going on straight through it, made of two of them, is paved whole: its ends
        // go on, a branch's end stays at the middle, under it)
        if near.len() >= 2 {
            let out_of = |k: usize| geom::end_heading(&paths[ends[k].1].pts, ends[k].2, 3.0);
            let straight = |a: usize, b: usize| geom::turn(out_of(a), out_of(b)).abs() > 155.0;
            let all: Vec<usize> = near.iter().copied().chain([k]).collect();
            let through = all.iter().any(|&a| all.iter().any(|&b| a < b && straight(a, b)));
            if !through {
                grow.push((i, e, paths[i].width * 0.5));
            } else if let Some(&m) = near.iter().find(|&&m| straight(k, m)) {
                // (the two going on through: their corner's outside filled, as two ends')
                let bend = 180.0 - geom::turn(out_of(k), out_of(m)).abs();
                if ends[m].1 == i {
                    // (a loop's two ends: they overlap a little, so it closes smoothly)
                    grow.push((i, e, paths[i].width * 0.5));
                } else if bend >= 8.0 {
                    grow.push((i, e, paths[i].width * 0.5 * (bend * 0.5).to_radians().tan()));
                }
            }
            continue;
        }
        if near.len() != 1 {
            continue;
        }
        // (a path's own two ends together are a loop: they overlap a little, so it closes
        // smoothly)
        if ends[near[0]].1 == i {
            grow.push((i, e, paths[i].width * 0.5));
            continue;
        }
        let (_, j, f) = ends[near[0]];
        let (pi, pj) = (&paths[i], &paths[j]);
        // (each "out of" heading points away from its path's body through the point)
        let hi = geom::end_heading(&pi.pts, e, 3.0);
        let hj = geom::end_heading(&pj.pts, f, 3.0);
        let bend = 180.0 - geom::turn(hi, hj).abs();
        if bend < 8.0 {
            continue;
        }
        let ext = (pi.width * 0.5 * (bend.min(120.0) * 0.5).to_radians().tan()).min(pi.width);
        grow.push((i, e, ext));
    }
    for (i, e, ext) in grow {
        let h = geom::end_heading(&paths[i].pts, e, 3.0);
        let tip = if e { paths[i].pts[paths[i].pts.len() - 1] } else { paths[i].pts[0] };
        let q = tip + geom::dir(h) * ext;
        if !clear(&paths[i], tip, q) {
            continue;
        }
        let p = &mut paths[i];
        if e { p.pts.push(q) } else { p.pts.insert(0, q) }
    }
}

/// Douglas–Peucker.
pub fn thin(p: &[V2], tol: f64) -> Vec<V2> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut stack = vec![(0usize, p.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let (mut far, mut at) = (0.0, a);
        for i in a + 1..b {
            let d = geom::dist_to_segment(p[i], p[a], p[b]);
            if d > far {
                far = d;
                at = i;
            }
        }
        if far > tol {
            keep[at] = true;
            stack.push((a, at));
            stack.push((at, b));
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

/// Zebras where OSM has a crossing on a street away from its junctions (more than the
/// junction's reach + 6 m from either end).
fn zebras(d: &Design, input: &Input) -> Vec<Zebra> {
    let mut out: Vec<Zebra> = Vec::new();
    let crossing_pts: Vec<V2> = input
        .points
        .iter()
        .filter(|p| p.tag("highway") == "crossing" && !matches!(p.tag("crossing"), "unmarked" | "no") && p.tag("crossing:markings") != "no")
        .map(|p| p.at)
        .chain(d.net.paths.iter().filter(|p| p.crossing).filter_map(|p| {
            // a crossing way: its middle
            let l = geom::length(&p.pts);
            (l > 0.0).then(|| geom::point_at(&p.pts, l * 0.5).0)
        }))
        .collect();
    for q in crossing_pts {
        let mut best: Option<(usize, f64, f64)> = None;
        for (i, st) in d.streets.iter().enumerate() {
            let pts = geom::chain_points(&st.segs, 1.0);
            let (along, off) = geom::project(&pts, q);
            if off.abs() <= st.section.kerb_offset(if off < 0.0 { 0 } else { 1 }) + 1.0 && best.map_or(true, |b| off.abs() < b.2) {
                best = Some((i, along, off.abs()));
            }
        }
        let Some((i, along, _)) = best else { continue };
        let st = &d.streets[i];
        let total = geom::chain_length(&st.segs);
        if along < 6.0 || along > total - 6.0 {
            continue; // (at a junction: the junction's own crosswalk)
        }
        if out.iter().any(|z| z.street == st.street && (z.along - along).abs() < 15.0) {
            continue;
        }
        out.push(Zebra { street: st.street, along, at: geom::chain_at(&st.segs, along).at });
    }
    out
}

/// A bridge deck's height over the ground for each level up (m).
/// How deep a tunnel's roadway runs below the ground, per level down (m).
pub const DEPTH: f64 = 7.0;
pub const DECK: f64 = 6.5;
/// The steepest an approach ramps up to a bridge, and the steepest a road may leave a
/// junction or a dead end to reach one (rise per metre).
const RAMP: f64 = 0.05;
const RAMP_MAX: f64 = 0.08;
/// How far apart a street's lift is given (m).
const LIFT_STEP: f64 = 5.0;

/// The height above the ground at `along` of a lift profile (interpolated; 0 when empty).
pub fn lift_at(lift: &[(f64, f64)], along: f64) -> f64 {
    match lift.iter().position(|(s, _)| *s >= along) {
        None => lift.last().map_or(0.0, |l| l.1),
        Some(0) => lift[0].1,
        Some(i) => {
            let ((s0, z0), (s1, z1)) = (lift[i - 1], lift[i]);
            z0 + (z1 - z0) * (along - s0) / (s1 - s0).max(1e-9)
        }
    }
}

/// The streets' heights above the ground (see [`Design::lifts`]). A street on a bridge (or a
/// layer above 0) stands at its level's deck height; the streets joined end to end with it
/// ramp up to it at 5 %, ending on the ground at junctions and dead ends (as steep as 8 % if
/// they must). Tunnels stay on the ground (the app leaves them out).
fn lifts(d: &Design) -> Vec<Vec<(f64, f64)>> {
    let n = d.streets.len();
    let level = |si: usize| -> f64 {
        let s = &d.net.streets[si];
        if s.tunnel {
            -((s.layer.unsigned_abs().max(1)) as f64) * DEPTH
        } else if s.bridge {
            (s.layer.max(1)) as f64 * DECK
        } else {
            (s.layer.max(0)) as f64 * DECK
        }
    };
    if !d.streets.iter().any(|st| level(st.street) != 0.0) {
        return vec![Vec::new(); n];
    }
    // the chains of streets joined end to end
    let by_street: std::collections::HashMap<usize, usize> = d.streets.iter().enumerate().map(|(i, st)| (st.street, i)).collect();
    let mut root: Vec<usize> = (0..n).collect();
    fn find(r: &mut [usize], mut i: usize) -> usize {
        while r[i] != i {
            r[i] = r[r[i]];
            i = r[i];
        }
        i
    }
    for (i, st) in d.streets.iter().enumerate() {
        for e in st.ends {
            if let EndAt::Joined { street, .. } = e {
                if let Some(&j) = by_street.get(&street) {
                    let (a, b) = (find(&mut root, i), find(&mut root, j));
                    root[a] = b;
                }
            }
        }
    }
    // each chain's raised points
    let mut raised: std::collections::HashMap<usize, Vec<(V2, f64)>> = Default::default();
    for (i, st) in d.streets.iter().enumerate() {
        let h = level(st.street);
        if h != 0.0 {
            let c = find(&mut root, i);
            raised.entry(c).or_default().extend(geom::chain_points(&st.segs, LIFT_STEP).into_iter().map(|p| (p, h)));
        }
    }
    let mut out = vec![Vec::new(); n];
    for (i, st) in d.streets.iter().enumerate() {
        let c = find(&mut root, i);
        let Some(up) = raised.get(&c) else { continue };
        let own = level(st.street);
        let total = geom::chain_length(&st.segs);
        let steps = (total / LIFT_STEP).ceil().max(1.0) as usize;
        // (ends where it must come down to the ground)
        let grounded = |e: EndAt| matches!(e, EndAt::Junction { .. } | EndAt::DeadEnd);
        let (g0, g1) = (grounded(st.ends[0]), grounded(st.ends[1]));
        let mut lift = Vec::with_capacity(steps + 1);
        for k in 0..=steps {
            let along = total * k as f64 / steps as f64;
            let p = geom::chain_at(&st.segs, along).at;
            // (up to the bridges, or else down to the tunnels, easing back to the ground at RAMP)
            let mut z = if own != 0.0 {
                own
            } else {
                let rise = up.iter().filter(|(_, h)| *h > 0.0).map(|(q, h)| h - RAMP * (p - *q).length()).fold(0.0, f64::max);
                let dip = up.iter().filter(|(_, h)| *h < 0.0).map(|(q, h)| h + RAMP * (p - *q).length()).fold(0.0, f64::min);
                if rise > 0.0 { rise } else { dip }
            };
            if g0 {
                let m = (RAMP_MAX * along).max(0.0);
                z = z.clamp(-m, m);
            }
            if g1 {
                let m = (RAMP_MAX * (total - along)).max(0.0);
                z = z.clamp(-m, m);
            }
            lift.push((along, z));
        }
        if lift.iter().any(|l| l.1.abs() > 0.05) {
            out[i] = lift;
        }
    }
    out
}
