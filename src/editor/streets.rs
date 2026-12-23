//! Streets built from a street model: the road types picked, the plans of pieces merged into one road, and
//! what a build reports.

use super::*;
use crate::street_model::union_root;

// Lookup only nearby triangles, including the actual kerb and corner
// geometry. Path nodes clipped away must not generate a second plate.
#[derive(Clone, Debug, Default)]
pub(crate) struct PlateCover {
    cells: std::collections::HashMap<(i32, i32), Vec<[DVec2; 3]>>,
    margin: f64,
}

impl PlateCover {
    fn cell(p: DVec2) -> (i32, i32) {
        ((p.x / 8.).floor() as i32, (p.y / 8.).floor() as i32)
    }

    pub(crate) fn new(tris: &[[DVec2; 3]], margin: f64) -> Self {
        let mut result = Self { cells: Default::default(), margin };
        for &[a,b,c] in tris {
            if (b-a).perp_dot(c-a).abs() < 1e-7 { continue; }
            let pad = DVec2::splat(margin);
            let lo = Self::cell(a.min(b).min(c) - pad);
            let hi = Self::cell(a.max(b).max(c) + pad);
            for x in lo.0..=hi.0 {
                for y in lo.1..=hi.1 {
                    result.cells.entry((x,y)).or_default().push([a,b,c]);
                }
            }
        }
        result
    }

    pub(crate) fn contains(&self, q: DVec2) -> bool {
        self.cells.get(&Self::cell(q)).is_some_and(|tris| tris.iter().any(|&[a,b,c]| {
            let edges = [(a,b),(b,c),(c,a)];
            let signs = edges.map(|(u,v)| (v-u).perp_dot(q-u));
            signs.iter().all(|&s| s >= 0.) || signs.iter().all(|&s| s <= 0.)
                || edges.iter().any(|&(u,v)| roads::dist_to_segment(q,u,v) < self.margin)
        }))
    }
}

// Probe the interior too. Both ends may be off-map or separated by a missing
// tile. Keep the original analytic arc between consecutive boundary cuts.
pub(super) fn map_runs(segs: &[Seg], inside: impl Fn(DVec2) -> bool) -> Vec<Vec<Seg>> {
    clipped_runs(segs, 8., inside)
}

pub(super) fn clipped_runs(segs: &[Seg], step: f64, inside: impl Fn(DVec2) -> bool) -> Vec<Vec<Seg>> {
    let mut runs: Vec<Vec<Seg>> = Vec::new();
    for g in segs {
        let steps = (g.length / step).ceil().max(1.) as usize;
        let mut on = inside(g.start);
        let mut from = 0.;
        for i in 1..=steps {
            let end = g.length * i as f64 / steps as f64;
            let next = inside(g.point(end));
            let mut to = end;
            if on != next {
                let mut lo = g.length * (i - 1) as f64 / steps as f64;
                let mut hi = end;
                for _ in 0..24 {
                    let mid = (lo + hi) * 0.5;
                    if inside(g.point(mid)) == on { lo = mid } else { hi = mid }
                }
                if next { from = hi + 0.1 } else { to = lo - 0.1 }
            }
            if on && (!next || i == steps) && to > from {
                let piece = if from == 0. && next { *g } else { g.piece(from, to) };
                match runs.last_mut() {
                    Some(r) if r.last().unwrap().end().distance(piece.start) < 0.05 => r.push(piece),
                    _ => runs.push(vec![piece]),
                }
            }
            on = next;
        }
    }
    runs
}

#[test]
fn clip_through_two_separate_tiles() {
    let g = Seg { start: DVec2::ZERO, heading: 0., length: 100., radius: 0. };
    let runs = map_runs(&[g], |p| (10.0..40.).contains(&p.y) || (60.0..90.).contains(&p.y));
    assert_eq!(runs.len(), 2);
    for r in runs { assert!((r[0].length - 29.8).abs() < 0.001); }
}

/// Whether `p` lies within 12 m of a place an author's junction was found at (see `aj_keep`).
/// A one-way road's traffic at one of its ends: `Some(true)` going away from the end into the
/// road (out of a junction there), `Some(false)` coming to it; `None` both ways or no lanes.
pub(super) fn one_way_out(m: &crate::assets::SplineModel, at_end: bool) -> Option<bool> {
    let dirs: Vec<i32> = m.def.paths.iter().filter(|p| p.kind == 0).map(|p| p.direction).collect();
    let along = match dirs.first()? {
        0 if dirs.iter().all(|d| *d == 0) => true,
        1 if dirs.iter().all(|d| *d == 1) => false,
        _ => return None,
    };
    // (traffic along the spline leaves its start and comes to its end)
    Some(along != at_end)
}

pub(super) fn aj_kept(keep: &std::collections::HashSet<(i64, i64)>, p: DVec2) -> bool {
    let c = ((p.x / 16.0).floor() as i64, (p.y / 16.0).floor() as i64);
    keep.contains(&c)
}

/// A spline by its IDCode, looked for first in the tiles round `near` (a linked piece lies in
/// the same tile or the next), then (`everywhere`) in all of them.
pub(super) fn find_near(doc: &Document, near: Option<TileKey>, id: i64, everywhere: bool) -> Option<(TileKey, &MapSpline)> {
    if id == 0 {
        return None;
    }
    if let Some(k) = near {
        for dx in -1..=1 {
            for dy in -1..=1 {
                let q = (k.0 + dx, k.1 + dy);
                if let Some(s) = doc.tiles.get(&q).and_then(|t| t.tile.splines.iter().find(|s| s.id == id && !s.deleted)) {
                    return Some((q, s));
                }
            }
        }
    }
    if everywhere { doc.find_spline(id) } else { None }
}

/// The length of a road from one end along its linked pieces (m, at most 200).
fn chain_length(doc: &Document, k: TileKey, id: i64, from_end: bool) -> f64 {
    let mut total = 0.0;
    let (mut k, mut id, mut fwd) = (k, id, !from_end);
    for _ in 0..20 {
        let Some(s) = doc.spline(k, id) else { break };
        total += s.length;
        let next = if fwd { s.next_id } else { s.prev_id };
        if next == 0 || total > 200.0 {
            break;
        }
        let Some((nk, ns)) = doc.tiles.iter().find_map(|(tk, t)| t.tile.splines.iter().find(|x| x.id == next && !x.deleted).map(|x| (*tk, x))) else { break };
        // (going on the same way when the next piece starts where this one ended)
        fwd = ns.prev_id == id;
        k = nk;
        id = next;
    }
    total
}

/// The spline types a street model is built with.
#[derive(Clone, Debug, Default)]
pub struct StreetTypes {
    /// By class (0 main, 1 street, 2 service): two-way type and one-way type.
    pub road: [(String, String); 3],
    pub path: String,
    /// Types with their carriageway widths: a street takes the nearest to its (measured) width.
    pub choices: Vec<crate::street_model::TypeChoice>,
    /// Make each street's own type with the road maker from these textures (roadway, paving).
    pub make: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// The ground layer laid under hardstanding: an apron at each dead end of a street, and the
    /// car parks and paved yards given in `paved`.
    pub apron: Option<usize>,
    /// Paved areas (closed outlines, world): car parks, yards.
    pub paved: Vec<Vec<DVec2>>,
    /// The designed heights of the roads where they leave the ground: the streets are laid at
    /// them, so their plates are made for the heights the roads end up at.
    pub heights: Option<std::sync::Arc<crate::street_model::Heights>>,
    /// The model's nodes whose junction has traffic lights (its signal heads stand at the
    /// kerb of each arm traffic comes in by, bound to the junction's light program).
    pub lights: std::collections::HashSet<usize>,
    /// Where footways cross the roads (world): an arm of a junction with one across it, near
    /// the junction, gets a zebra crossing.
    pub crossings: Vec<DVec2>,
    pub unmarked: std::collections::HashSet<usize>,
    pub approaches: std::collections::HashSet<(usize, bool)>,
    /// Marked crossings away from junctions, by street index.
    pub midblock: std::collections::HashMap<usize, Vec<DVec2>>,
    /// Where junction objects are written: with it, junctions of three or more roads are made
    /// of a standard shape (see `cjunction::template`), else plates to the roads' ends.
    pub templates: Option<crate::install::Roots>,
    /// The junctions (their nodes, world) OSM maps as mini roundabouts: made one where it fits.
    pub minis: Vec<DVec2>,
}

/// A merge (or diverge) as it is laid: its long plate runs `lu` metres back up the main road
/// from the model's node and `ld` on down it; the slip road ends (or starts) at `at`, beside
/// the plate's upstream end (a merge) or downstream end (a diverge), running `heading`; it
/// leaves its own course `approach` metres from there.
#[derive(Clone, Copy, Debug)]
pub struct MergePlan {
    pub m: crate::street_model::Merge,
    pub lu: f64,
    pub ld: f64,
    pub at: DVec2,
    pub heading: f64,
    pub approach: f64,
}

fn close_forks(net: &crate::street_model::Network, i: usize, length: f64) -> bool {
    let s = &net.streets[i];
    s.oneway && !s.ring && length < 32. && s.ends.iter().all(|&n| net.degree(n) >= 3)
        && s.ends.iter().any(|&n| net.merges.iter().any(|m| m.node == n))
}

/// The merges of the model as they can be laid with these types (one that has no room is
/// left out: an ordinary junction is made there).
pub fn merge_plans(net: &crate::street_model::Network, typ: &[Option<(String, f64)>], assets: &mut Assets) -> Vec<MergePlan> {
    let len = |si: usize| net.streets[si].axis.windows(2).map(|w| (w[1] - w[0]).length()).sum::<f64>();
    let mut out: Vec<MergePlan> = Vec::new();
    let mut taken: std::collections::HashSet<(usize, bool)> = Default::default();
    for m in &net.merges {
        // Two nearby forks share the short connector. A long merge plate
        // would consume the space needed for the other junction.
        if [m.main_in, m.main_out].iter().any(|&i| close_forks(net, i, len(i))) { continue; }
        let beside = if m.diverge { m.main_out } else { m.main_in };
        let (Some(main_t), Some(ramp_t), Some(_), Some(_)) = (&typ[beside], &typ[m.ramp], &typ[m.main_in], &typ[m.main_out]) else { continue };
        let (Some(me), Some(re)) = (assets.spline(&main_t.0).and_then(|x| crate::pocket::extent(&x)), assets.spline(&ramp_t.0).and_then(|x| crate::pocket::extent(&x))) else { continue };
        // (edge to edge: the main road's outer edge on the slip road's side, the slip road's
        // edge on the main road's side; the splines run the way their traffic does)
        let o = if m.right { me.1 as f64 - re.0 as f64 } else { re.1 as f64 - me.0 as f64 };
        let t = (net.way_at(m.main_in, true, 15.0) + net.way_at(m.main_out, false, 15.0)).normalize_or_zero();
        if t == DVec2::ZERO {
            continue;
        }
        let class = net.streets[m.main_in].class.min(net.streets[m.main_out].class);
        let full = if class == 0 { 60.0 } else { 36.0 };
        let (mut lu, mut ld) = if m.diverge { (full * 0.6, full * 0.4) } else { (full * 0.4, full * 0.6) };
        let f = 1f64.min(0.45 * len(m.main_in) / lu).min(0.45 * len(m.main_out) / ld);
        lu *= f;
        ld *= f;
        if lu + ld < 14.0 {
            continue;
        }
        // (the slip road leaves its course this far before its end, and keeps the rest: as far
        // as it has room for, at most half of it, the other half being its other end's)
        // (a short slip road: the plate's part beside it shortened to what it has room for)
        let approach = ((if m.diverge { ld } else { lu }) + 30.0).max(o * 4.0).min(0.48 * len(m.ramp));
        let bend = o.max(8.0);
        let room = approach - bend;
        if room < 6.0 {
            continue;
        }
        if m.diverge { ld = ld.min(room) } else { lu = lu.min(room) }
        if lu + ld < 14.0 || !taken.insert((m.ramp, !m.diverge)) {
            continue;
        }
        let nrm = if m.right { DVec2::new(t.y, -t.x) } else { DVec2::new(-t.y, t.x) };
        let p = net.nodes[m.node];
        let at = if m.diverge { p + t * ld + nrm * o } else { p - t * lu + nrm * o };
        out.push(MergePlan { m: *m, lu, ld, at, heading: roads::heading_of(t), approach });
    }
    out
}

/// A slip road's axis with its ends brought alongside the main roads: the axis kept up to
/// `approach` metres from such an end, fitted, and carried on from there by two arcs to the
/// end given (where, which way). `ends`: for its start and for its end.
pub(super) fn slip_axis(axis: &[DVec2], class: u8, ends: [Option<(DVec2, f64, f64)>; 2]) -> Option<Vec<Seg>> {
    let total: f64 = axis.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    // (the point `d` metres along)
    let at = |d: f64| -> (usize, DVec2) {
        let mut run = 0.0;
        for (i, w) in axis.windows(2).enumerate() {
            let l = (w[1] - w[0]).length();
            if run + l >= d {
                return (i, w[0] + (w[1] - w[0]) * ((d - run) / l.max(1e-9)));
            }
            run += l;
        }
        (axis.len() - 2, axis[axis.len() - 1])
    };
    let a = ends[0].map(|e| e.2).unwrap_or(0.0);
    let b = total - ends[1].map(|e| e.2).unwrap_or(0.0);
    if b - a < 5.0 {
        return None;
    }
    let (ia, pa) = at(a);
    let (ib, pb) = at(b);
    let mut kept: Vec<DVec2> = vec![pa];
    kept.extend(axis[ia + 1..=ib].iter().copied().filter(|q| (*q - pa).length() > 0.5 && (*q - pb).length() > 0.5));
    kept.push(pb);
    let mut segs = crate::street_model::fit_g1(&kept, class);
    if segs.is_empty() {
        return None;
    }
    let link = |p: DVec2, hp: f64, q: DVec2, hq: f64| -> Option<Vec<Seg>> {
        // If the forced parallel approach needs a tight reverse bend,
        // keep the original approach and build a junction instead.
        let gentle = |s: &Vec<Seg>| s.iter().all(|g| g.radius == 0. || g.radius.abs() >= 18.);
        roads::biarc(p, hp, q, hq).filter(gentle)
            .or_else(|| crate::ed_author::chain_through(&[p, q], Some(hp), Some(hq)).ok().filter(gentle))
    };
    if let Some((p, h, _)) = ends[0] {
        let first = segs[0];
        let mut lead = link(p, h, first.start, first.heading)?;
        lead.extend(segs);
        segs = lead;
    }
    if let Some((p, h, _)) = ends[1] {
        let last = *segs.last().unwrap();
        segs.extend(link(last.end(), last.end_heading(), p, h)?);
    }
    Some(segs)
}

/// What `build_streets` made.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct StreetReport {
    #[serde(skip)]
    pub(crate) cover: PlateCover,
    pub loops_merged: usize,
    /// Roundabouts laid as rings.
    pub rings: usize,
    /// Junctions made of a standard shape, and where one did not fit (why).
    pub templates: usize,
    pub not_templates: Vec<String>,
    /// The paved areas (aprons at dead ends, car parks): outlines in world metres.
    pub hardstanding: Vec<Vec<[f64; 2]>>,
    pub aprons: usize,
    pub trees_off_paving: usize,
    pub paved: usize,
    pub streets: usize,
    pub pieces: usize,
    pub plates: usize,
    /// Junctions made with traffic lights.
    pub lit: usize,
    /// Merges and diverges laid as slip roads alongside, with their long plates.
    pub merges: usize,
    /// Merges and diverges the model has (those with no room are ordinary junctions), and
    /// where those laid alongside are.
    pub merges_found: usize,
    pub merge_at: Vec<[f64; 2]>,
    /// Drives and yard roads ended at a street's edge, with no plate.
    pub drives: usize,
    pub joined: usize,
    pub paths: usize,
    pub skipped: Vec<String>,
}

impl Editor {
    /// A junction plate from road ends given by the street model (the arms are named, never
    /// searched for): three or more ends cut back and plated; two ends joined (in line: linked;
    /// at an angle or of different widths: a bend or a taper). Whether anything was made.
    pub fn plate_from_ends(&mut self, assets: &mut Assets, ends: &[(TileKey, i64, bool)]) -> Result<bool, String> {
        self.plate_from_ends_with(assets, ends, &PlateAsk::default())
    }

    /// As `plate_from_ends`, with what is asked for over the road styles' defaults.
    pub fn plate_from_ends_with(&mut self, assets: &mut Assets, ends: &[(TileKey, i64, bool)], ask: &PlateAsk) -> Result<bool, String> {
        self.plate_collect(assets, ends, ask, None)
    }

    fn plate_collect(&mut self, assets: &mut Assets, ends: &[(TileKey, i64, bool)], ask: &PlateAsk, surface: Option<&mut Vec<[DVec2; 3]>>) -> Result<bool, String> {
        let (Some(content), asphalt) = (self.content_dir.clone(), self.asphalt.clone()) else { return Err("no content folder".into()) };
        let styles = self.road_styles.clone();
        let (follow, adapt) = (self.follow_ground, self.auto_adapt);
        let Some(doc) = self.doc.as_ref() else { return Err("no map".into()) };
        // each end: where, which way it points out of its road, its half width
        let mut info: Vec<(TileKey, i64, bool, DVec3, f64, f64)> = Vec::new();
        for &(k, id, at_end) in ends {
            let Some(sp) = doc.spline(k, id) else { continue };
            let half = assets.spline(&sp.file).map(|m| m.half_width as f64).unwrap_or(3.0);
            let c = omsi_geometry::SplineCurve::from_map(sp, tile_origin(k));
            if at_end {
                info.push((k, id, true, c.end_point(), roads::norm_deg(c.heading_at(sp.length) + 180.0), half));
            } else {
                info.push((k, id, false, c.point_at(0.0), c.heading_at(0.0), half));
            }
        }
        if info.len() < 2 {
            return Err(format!("{} of {} ends found", info.len(), ends.len()));
        }
        let centre = info.iter().map(|e| e.3).sum::<DVec3>() / info.len() as f64;
        let headings: Vec<f64> = info.iter().map(|e| e.4).collect();
        // (which way each arm's traffic goes: out of the junction, into it, or both ways)
        let flows: Vec<Option<bool>> = info.iter().map(|e| doc.spline(e.0, e.1).and_then(|sp| assets.spline(&sp.file)).and_then(|m| one_way_out(&m, e.2))).collect();
        // (the two carriageways of a divided road, one coming in and one going out side by side,
        // meet at a narrow angle with an island between them, not a kerb's corner: not the
        // sharpest corner the plate is made round)
        let pair = |i: usize, j: usize, angle: f64| headings.len() >= 3 && angle < 70.0 && matches!((flows[i], flows[j]), (Some(a), Some(b)) if a != b);
        let corners: Vec<(usize, usize, f64)> = (0..headings.len())
            .flat_map(|i| (i + 1..headings.len()).map(move |j| (i, j)))
            .map(|(i, j)| (i, j, (roads::norm_deg(headings[i] - headings[j] + 180.0) - 180.0).abs()))
            .filter(|&(i, j, a)| !pair(i, j, a))
            .collect();
        let sharpest = corners.iter().map(|c| c.2).fold(180.0f64, f64::min);
        let halves: Vec<f64> = info.iter().map(|e| e.5).collect();
        let doc = self.doc.as_mut().unwrap();
        if info.len() == 2 {
            let step = (halves[0] - halves[1]).abs();
            // in line and of one width: the two roads simply go on into each other; where they
            // do not meet exactly (a step or a kink, however small), both are cut back a little
            // and a smooth piece of the same road laid between them
            // (of one width at any angle: a bend of the road itself, never a plate)
            if step < 0.25 {
                let gap = (info[0].3 - info[1].3).length();
                let kink = 180.0 - sharpest;
                if gap < 0.02 && kink < 0.3 {
                    return Ok(crate::check::apply_link(doc, (info[0].0, info[0].1, info[0].2), (info[1].0, info[1].1, info[1].2)));
                }
                let shortest = info.iter().map(|e| chain_length(doc, e.0, e.1, e.2)).fold(f64::MAX, f64::min);
                // (room for an arc of twice the road's half width, at least 4 m, round the bend)
                let r = (2.0 * halves[0]).max(4.0);
                let back = (r * (kink.to_radians() * 0.5).tan() + 0.5 + gap * 4.0).min(shortest * 0.4);
                let file = doc.spline(info[0].0, info[0].1).map(|s| s.file.clone()).unwrap_or_default();
                let cut: Vec<(TileKey, i64, bool)> = info.iter().filter_map(|e| if back > 0.05 { doc.trim(e.0, e.1, e.2, back) } else { Some((e.0, e.1, e.2)) }).collect();
                if cut.len() != 2 {
                    return Err("joint: a road could not be cut back".into());
                }
                let (Some(a), Some(b)) = (crate::ed_author::end_of(doc, cut[0]), crate::ed_author::end_of(doc, cut[1])) else { return Err("joint: ends lost".into()) };
                let segs = crate::ed_author::chain_through(&[a.0.truncate(), b.0.truncate()], Some(a.1), Some(roads::norm_deg(b.1 + 180.0)))?;
                crate::ed_author::lay_chain_in(doc, &file, &segs, Some(cut[0]), Some(cut[1]), 0.0)?;
                return Ok(true);
            }
            let back = if adapt && step >= 0.25 { taper_back(step) } else { halves.iter().cloned().fold(3.0, f64::max) + 2.0 };
            // (never more than 40 % of the shorter road: a short piece is not eaten by its joint)
            let shortest = info.iter().filter_map(|e| doc.spline(e.0, e.1).map(|_s| chain_length(doc, e.0, e.1, e.2))).fold(f64::MAX, f64::min);
            let back = match ask.back {
                Some(b) => b.max(0.0),
                None => back.min(shortest * 0.4).max(1.0),
            };
            let arms: Vec<crate::junction::Arm> = info.iter().filter_map(|e| if back > 0.01 { doc.trim(e.0, e.1, e.2, back) } else { Some((e.0, e.1, e.2)) }).map(|x| crate::junction::Arm { key: x.0, id: x.1, at_end: x.2 }).collect();
            if arms.len() != 2 {
                return Err(format!("joint: {} arms left after cutting back {back:.1} m", arms.len()));
            }
            join_two(doc, assets, adapt, follow, &content, asphalt.as_deref(), &arms[0], &arms[1]);
            return Ok(true);
        }
        let corner = info.iter().filter_map(|e| doc.spline(e.0, e.1).map(|s| styles.get(&s.file).corner)).fold(1.0f64, f64::max).clamp(0.5, 3.0);
        let r = crate::junction::radius_of_corners(&halves, &corners) * corner;
        // (paths meet in a small paved plate: a fixed short cut-back, not the roads' clearance)
        let footway = halves.iter().all(|h| *h <= 2.5);
        let back = if footway { vec![2.5; info.len()] } else { crate::junction::cut_back(doc, assets, &info.iter().map(|e| Some((e.0, e.1, e.2))).collect::<Vec<_>>(), r) };
        // (no arm is cut back by more than 45 % of its road: an arm is never eaten by its plate)
        let back: Vec<f64> = match (&ask.backs, ask.back) {
            // (asked for, end by end: a merge's long plate)
            (Some(b), _) if b.len() == info.len() => b.iter().map(|x| x.max(0.0)).collect(),
            // (asked for: the roads already end where the plate is to begin, or this far back)
            (_, Some(b)) => vec![b.max(0.0); info.len()],
            _ => info.iter().zip(back).map(|(e, b)| b.min(chain_length(doc, e.0, e.1, e.2) * 0.45).max(0.5)).collect(),
        };
        let arm_dbg: Vec<(i64, bool, f64, f64, i64, i64)> = info.iter().map(|e| { let s = doc.spline(e.0, e.1); (e.1, e.2, (chain_length(doc, e.0, e.1, e.2) * 10.0).round() / 10.0, s.map(|s| (s.length * 10.0).round() / 10.0).unwrap_or(-1.0), s.map(|s| s.prev_id).unwrap_or(0), s.map(|s| s.next_id).unwrap_or(0)) }).collect();
        let arms: Vec<crate::junction::Arm> = info.iter().zip(&back).filter_map(|(e, b)| if *b > 0.01 { doc.trim(e.0, e.1, e.2, *b) } else { Some((e.0, e.1, e.2)) }).map(|x| crate::junction::Arm { key: x.0, id: x.1, at_end: x.2 }).collect();
        if arms.len() < 3 {
            return Err(format!("{} of {} arms left after cutting back {:?} (arms: {:?})", arms.len(), info.len(), back.iter().map(|b| (b * 10.0).round() / 10.0).collect::<Vec<_>>(), arm_dbg));
        }
        // (cut back further where a corner has no room to be rounded off: a side street cut
        // back to the main road's kerb met it in a sharp corner; a few times over, as an arm cut
        // back can bring its other corner's kerb lines to meet inside the plate)
        let mut arms = arms;
        if !footway && ask.back.is_none() && ask.backs.is_none() {
            for _ in 0..2 {
                let extra = crate::junction::corner_room_at_least(doc, assets, &arms, 8.0, 5.0);
                let mut cut = false;
                for (a, e) in arms.iter_mut().zip(extra) {
                    let e = e.min(reach_along(doc, a.key, a.id, a.at_end) * 0.45 - 1.0);
                    if e > 0.05 {
                        if let Some(x) = doc.trim(a.key, a.id, a.at_end, e) {
                            *a = crate::junction::Arm { key: x.0, id: x.1, at_end: x.2 };
                            cut = true;
                        }
                    }
                }
                if !cut {
                    break;
                }
            }
        }
        let mut opts = style_options(doc, &styles, &arms, centre);
        // (the right of way asked for, each arm's sign by the way it now runs out, cut back)
        if let Some(p) = ask.priority.as_ref().filter(|p| p.len() == arms.len() && arms.len() == info.len()) {
            use crate::traffic_rules::ArmSign;
            opts.signs = arms
                .iter()
                .zip(p)
                .filter_map(|(a, first)| {
                    let sp = doc.spline(a.key, a.id)?;
                    let c = omsi_geometry::SplineCurve::from_map(sp, tile_origin(a.key));
                    let out = if a.at_end { roads::norm_deg(c.heading_at(sp.length) + 180.0) } else { c.heading_at(0.0) };
                    Some((out, if *first { ArmSign::Priority } else { ArmSign::GiveWay }))
                })
                .collect();
        }
        if let Some(l) = ask.lights {
            opts.lights = l;
        }
        if let Some(c) = &ask.crossings {
            // (by the arms as given: the heading out of the junction along each)
            opts.crossings = c.iter().filter_map(|&i| info.get(i)).map(|e| roads::heading_of(e.3.truncate() - centre.truncate())).collect();
        }
        match crate::junction::make_with_surface(doc, assets, &content, asphalt.as_deref(), centre, &arms, &opts, surface) {
            Ok(_) => {
                if follow {
                    let e = arm_ends_world(doc, &arms);
                    let reach = crate::junction::reach(doc, assets, centre, &arms).max(back.iter().cloned().fold(r, f64::max) * 1.1);
                    conform_disc(doc, centre, reach, &e);
                }
                Ok(true)
            }
            Err(e) => Err(format!("plate: {e}")),
        }
    }

    /// A junction of a standard shape where the roads of `ends` meet at `centre` (see
    /// `cjunction::template`): the arms set square or on 15° steps, the corners as round as
    /// the roads' class wants, the right of way, lights and crossings as asked, the roads cut
    /// back and bent onto the arms, one object written. Nothing is changed when it does not
    /// fit (a road too short, a shape that does not close): the reason comes back.
    pub fn template_junction(&mut self, assets: &mut Assets, roots: &crate::install::Roots, ends: &[(TileKey, i64, bool)], ask: &PlateAsk, centre: DVec2, pavement: &mut Vec<[DVec2; 3]>, compact_drive: bool) -> Result<(), String> {
        use crate::cjunction::{template, Control};
        let (asphalt, follow) = (self.asphalt.clone(), self.follow_ground);
        let Some(doc) = self.doc.as_ref() else { return Err("no map".into()) };
        // (the middle of the roads' ends: two junctions close together made one have their
        // roads ending apart)
        let pts: Vec<DVec2> = ends.iter().filter_map(|e| crate::ed_author::end_of(doc, *e)).map(|e| e.0.truncate()).collect();
        let centre = if pts.len() == ends.len() && pts.iter().any(|p| (*p - centre).length() > 2.0) { pts.iter().sum::<DVec2>() / pts.len() as f64 } else { centre };
        if pts.len() != ends.len() {
            return Err("a road end is missing".into());
        }
        let (mut d, through) = crate::cjunction::map::Draft::from_ends(doc, assets, centre, ends).ok_or("an end is no road")?;
        if d.junction.arms.len() < 3 {
            return Err("fewer than three roads".into());
        }
        // (footways meeting: a small paved plate of their own)
        if d.junction.arms.iter().all(|a| a.profile.lanes.iter().all(|l| l.kind != 0)) {
            return Err("paths only".into());
        }
        let headings: Vec<f64> = d.junction.arms.iter().map(|a| a.heading).collect();
        let widths: Vec<f64> = d.junction.arms.iter().map(|a| a.profile.roadway_width()).collect();
        // Preserve surveyed tangents before trying a regularised layout.
        let set = headings.clone();
        for ((a, h), q) in d.junction.arms.iter_mut().zip(&set).zip(&through) {
            // (turned round its road's point out along it: the road meets it there in line)
            a.heading = *h;
            a.shift = (*q - centre).dot(roads::right(*h));
            if a.shift.abs() < 0.3 {
                a.shift = 0.0;
            }
            a.crosswalk = false;
            a.stop_line = false;
        }
        if let Some(c) = &ask.crossings {
            for &i in c {
                if let Some(a) = d.junction.arms.get_mut(i) {
                    a.crosswalk = true;
                }
            }
        }
        // the right of way, by the ends as given: the main road through (the widest pair going
        // on straight, when it is wider than the rest), or as asked
        let first: Option<Vec<bool>> = ask.priority.clone().filter(|p| p.len() == d.junction.arms.len()).or_else(|| {
            let (i, j) = template::through_pair(&set, &widths)?;
            let main = widths[i].min(widths[j]);
            let rest = (0..widths.len()).filter(|k| *k != i && *k != j).map(|k| widths[k]).fold(0.0, f64::max);
            (main > rest + 0.5).then(|| (0..widths.len()).map(|k| k == i || k == j).collect())
        });
        let lights = ask.lights == Some(true);
        let slots = d.sort();
        let ids: Vec<u32> = d.junction.arms.iter().map(|a| a.id).collect();
        if lights {
            d.junction.control = Control::Lights;
            d.junction.arms.iter_mut().for_each(|a| a.stop_line = true);
        } else if let Some(f) = &first {
            d.junction.control = Control::Priority;
            d.junction.major = f.iter().enumerate().filter(|(_, m)| **m).map(|(old, _)| ids[slots[old]]).collect();
            for (old, m) in f.iter().enumerate() {
                d.junction.arms[slots[old]].stop_line = !*m;
            }
        }
        // the corners: round for the roads' class, smaller where the shape has no room for it
        let n = d.junction.arms.len();
        let base: Vec<f64> = (0..n).map(|i| template::corner_radius(d.junction.arms[i].profile.roadway_width() / 2.0, d.junction.arms[(i + 1) % n].profile.roadway_width() / 2.0)).collect();
        // what each arm gets: by how the junction is ruled and the roads' sizes, and (among
        // ways alike) by the place, so junctions alike are not all made the same
        let pick = template::pick_at(centre);
        let major: Vec<bool> = d.junction.arms.iter().map(|a| d.junction.major.contains(&a.id)).collect();
        let two_way = |a: &crate::cjunction::Arm| a.profile.cars(crate::cjunction::Way::In).next().is_some() && a.profile.cars(crate::cjunction::Way::Out).next().is_some();
        let kits: Vec<template::ArmKit> = d
            .junction
            .arms
            .iter()
            .enumerate()
            .map(|(i, a)| {
                let wide = a.profile.roadway_width() >= 6.0 && two_way(a);
                match d.junction.control {
                    _ if !wide => template::ArmKit::Plain,
                    Control::Lights if a.profile.roadway_width() >= 6.5 || pick % 3 != 0 => template::ArmKit::Pocket,
                    Control::Priority if major[i] => match pick % 3 {
                        0 => template::ArmKit::Pocket,
                        1 if a.crosswalk => template::ArmKit::Refuge,
                        _ => template::ArmKit::Plain,
                    },
                    _ if a.crosswalk && a.profile.roadway_width() >= 7.0 && pick % 2 == 0 => template::ArmKit::Refuge,
                    _ => template::ArmKit::Plain,
                }
            })
            .collect();
        // (slip lanes round square corners between two wide roads at traffic lights)
        let slips: Vec<bool> = (0..n)
            .map(|i| {
                let (a, b) = (&d.junction.arms[i], &d.junction.arms[(i + 1) % n]);
                let gap = roads::norm_deg(b.heading - a.heading);
                d.junction.control == Control::Lights && pick % 2 == 0 && (75.0..=105.0).contains(&gap) && a.profile.roadway_width() >= 6.5 && b.profile.roadway_width() >= 6.5
            })
            .collect();
        let left_hand = d.junction.left_hand;
        let mut last = Err(String::from("no shape tried"));
        let rich = kits.iter().any(|k| *k != template::ArmKit::Plain);
        let any_slip = slips.iter().any(|x| *x);
        let mut kinds = if compact_drive || n >= 5 || !lights { vec![(false, false)] } else { vec![(rich, any_slip), (rich, false), (false, false)] };
        kinds.dedup();
        let tries: Vec<(bool, bool, f64)> = kinds.into_iter().flat_map(|(k, s)| [1.0, 0.6, 0.35].map(|f| (k, s, f))).collect();
        // Keep the original link order through every trial. A failed fit can
        // shorten tapers, so each candidate starts from the same draft.
        let original = d;
        let mut layouts = vec![original.clone()];
        let mut alternatives = vec![template::regular(&headings, &widths)];
        for gap in [45.0, 35.0, 25.0] {
            if let Some(h) = template::spread(&headings, gap) {
                if !alternatives.contains(&h) {
                    alternatives.push(h);
                }
            }
        }
        for h in alternatives {
            if h == set {
                continue;
            }
            let mut candidate = original.clone();
            for (old, &slot) in slots.iter().enumerate() {
                let a = &mut candidate.junction.arms[slot];
                a.heading = h[old];
                // Keep staggered junctions staggered, rotating each approach
                // around its own end instead of the distant point on the road.
                a.shift = (pts[old] - centre).dot(roads::right(a.heading));
            }
            candidate.sort();
            layouts.push(candidate);
        }
        let mut trials: Vec<_> = tries.into_iter().map(|(k, s, f)| (0, k, s, f)).collect();
        for i in 1..layouts.len() {
            trials.extend([1.0, 0.55, 0.25].map(|f| (i, false, false, f)));
        }
        for (layout, use_kits, use_slips, f) in trials {
            if compact_drive && layout != 0 { break; }
            let mut d = layouts[layout].clone();
            for (i, (a, r)) in d.junction.arms.iter_mut().zip(&base).enumerate() {
                let r = if layout == 0 { *r } else {
                    let other = &layouts[layout].junction.arms[(i + 1) % n];
                    template::corner_radius(a.profile.roadway_width() / 2.0, other.profile.roadway_width() / 2.0)
                };
                let slip = use_slips && slips[i];
                a.corner = if compact_drive { (3.5 * f).max(2.0) } else if slip { (r * 2.0).max(15.0) * f.max(0.6) } else { r * f };
                // The inside kerb of a shallow fork needs a long fillet:
                // the rear axle cuts inside the lane through the turn.
                let next = &layouts[layout].junction.arms[(i + 1) % n];
                let gap = roads::norm_deg(next.heading - a.heading);
                let wide_single = |arm: &crate::cjunction::Arm| arm.profile.roadway_width() >= 5.
                    && arm.profile.cars(crate::cjunction::Way::In).count() + arm.profile.cars(crate::cjunction::Way::Out).count() == 1;
                if !slip && (120.0..=160.0).contains(&gap) && (wide_single(a) || wide_single(next)) {
                    a.corner = a.corner.max(24. * f.sqrt());
                }
                a.slip = slip.then_some(4.0);
                template::arm_kit(a, if use_kits { kits[i] } else { template::ArmKit::Plain }, false, left_hand);
            }
            let fitted = self.fit_shrinking(&mut d);
            match fitted {
                Ok((cuts, plan)) => {
                    if compact_drive && cuts.iter().any(|&cut| cut > 16.) { continue; }
                    let doc = self.doc.as_mut().unwrap();
                    // (each road cut back first as far as its bend onto the arm needs)
                    for (l, c) in d.links.iter_mut().zip(&cuts) {
                        if let (Some(crate::cjunction::map::Link::End { key, id, at_end }), true) = (*l, *c > 0.05) {
                            let (key, id, at_end) = doc.trim(key, id, at_end, *c).ok_or("a road could not be cut back")?;
                            *l = Some(crate::cjunction::map::Link::End { key, id, at_end });
                        }
                    }
                    crate::cjunction::map::put(doc, roots, &mut d, &plan, asphalt.as_deref(), follow)?;
                    pavement.extend(d.junction.triangles(&plan).into_iter().map(|t| t.p.map(|v| d.centre + v.truncate())));
                    return Ok(());
                }
                Err(e) => last = Err(e),
            }
        }
        last
    }

    /// A roundabout of a standard size (see `cjunction::template::roundabout`) for `ring`, the
    /// roads of `ends` (and those ending just outside it, facing it) its arms: each comes in
    /// straight at the middle, its ways in and out parted round an island, a give-way line at
    /// the ring and a zebra crossing a car's length out where `crossings` has one; one object
    /// written, the roads cut back and bent onto it. Nothing is changed when it does not fit.
    pub fn template_roundabout(&mut self, assets: &mut Assets, roots: &crate::install::Roots, ring: &crate::street_model::Ring, ends: &[(TileKey, i64, bool)], crossings: &[DVec2]) -> Result<(), String> {
        use crate::cjunction::template;
        let first = template::roundabout(ring.radius, ring.lanes as u32).ok_or("too big for a standard ring")?;
        let looks = template::looks(&roots.omsi);
        let pick = template::pick_at(ring.centre);
        let (asphalt, follow) = (self.asphalt.clone(), self.follow_ground);
        let content = self.content_dir.clone();
        let Some(doc) = self.doc.as_ref() else { return Err("no map".into()) };
        let r0 = ring.radius.max(crate::roundabout::MIN_RADIUS);
        // (a mini roundabout, made at a junction's node: its roads' ends there, no others)
        let ends = if ring.radius < crate::street_model::RING_MIN { ends.to_vec() } else { super::ring::ends_facing(doc, assets, content.as_deref(), ring.centre, r0 - 0.5, r0 + 12.0, &[], ends) };
        if ends.len() < 2 {
            return Err("fewer than two roads".into());
        }
        let c = ring.centre;
        let (base, through) = crate::cjunction::map::Draft::from_ends(doc, assets, c, &ends).ok_or("an end is no road")?;
        // the sizes tried: the nearest, then bigger (more room round for the arms), each with its
        // corners as round as they go, then tighter
        let at = template::RING_SIZES.iter().position(|r| *r >= first.radius - 1e-9).unwrap_or(0);
        let mut last = String::from("no size tried");
        // (the nearest size, the one smaller, then bigger ones)
        let sizes: Vec<f64> = [Some(at), at.checked_sub(1), Some(at + 1), Some(at + 2)].into_iter().flatten().filter_map(|i| template::RING_SIZES.get(i).copied()).filter(|r| *r >= first.radius - 1e-9 || first.lanes == 1 || *r >= 17.5).collect();
        for (size, flare, aside) in sizes.into_iter().flat_map(|s| [(s, 1.0, 0.35), (s, 0.6, 0.35), (s, 0.6, 0.6)]) {
            {
                let mut spec = first.clone();
                spec.radius = size;
                spec.flare = (first.flare * flare * size / first.radius).clamp(5.0, 15.0);
                template::dress(&mut spec, &looks, pick);
                let mut d = base.clone();
                for (a, q) in d.junction.arms.iter_mut().zip(&through) {
                    // (on its road's line where that passes near enough the middle, else straight
                    // in at it)
                    if a.shift.abs() > aside * spec.radius {
                        a.heading = roads::heading_of(*q - c);
                        a.shift = 0.0;
                    }
                    template::ring_arm(a, &spec);
                    let (h, sh) = (a.heading, a.shift);
                    a.crosswalk = crossings.iter().any(|x| {
                        let v = *x - c;
                        let along = v.dot(roads::dir(h));
                        along > spec.radius && along < spec.radius + 25.0 && (v.dot(roads::right(h)) - sh).abs() < 6.0
                    });
                }
                // (level: a ring does not lean)
                d.junction.slope = [0.0, 0.0];
                d.junction.ring = Some(spec.clone());
                d.sort();
                // (each arm set again on its road's line out where the road joins it, if that
                // passes near enough the middle)
                if let Some(doc) = self.doc.as_ref() {
                    let plan = d.junction.plan();
                    let before: Vec<(f64, f64)> = d.junction.arms.iter().map(|a| (a.heading, a.shift)).collect();
                    d.aim_at_roads(doc, &plan);
                    for (a, b) in d.junction.arms.iter_mut().zip(before) {
                        if a.shift.abs() > aside * spec.radius {
                            (a.heading, a.shift) = b;
                        }
                    }
                    d.sort();
                }
                match self.fit_shrinking(&mut d) {
                    Ok((cuts, plan)) => {
                        let doc = self.doc.as_mut().unwrap();
                        for (l, cut) in d.links.iter_mut().zip(&cuts) {
                            if let (Some(crate::cjunction::map::Link::End { key, id, at_end }), true) = (*l, *cut > 0.05) {
                                let (key, id, at_end) = doc.trim(key, id, at_end, *cut).ok_or("a road could not be cut back")?;
                                *l = Some(crate::cjunction::map::Link::End { key, id, at_end });
                            }
                        }
                        return crate::cjunction::map::put(doc, roots, &mut d, &plan, asphalt.as_deref(), follow).map(|_| ());
                    }
                    Err(e) => last = e,
                }
            }
        }
        Err(last)
    }

    /// A standard junction's draft brought to fit its roads: where a road is short (between it
    /// and a junction near it) its arm's layout (a roundabout's island, a turning lane, a
    /// refuge) is made shorter, then left out. Gives back how far to cut each road back, and
    /// the shape.
    fn fit_shrinking(&self, d: &mut crate::cjunction::map::Draft) -> Result<(Vec<f64>, crate::cjunction::geom::Plan), String> {
        let doc = self.doc.as_ref().ok_or("no map")?;
        let mut level = vec![0u8; d.junction.arms.len()];
        let mut last = String::new();
        for _ in 0..3 {
            let plan = d.junction.plan();
            if let Some(p) = plan.problems.first() {
                return Err(p.clone());
            }
            if crate::cjunction::geom::triangulate(&plan.roadway).is_none() {
                return Err("its shape does not close".into());
            }
            let each: Vec<Result<f64, String>> = (0..d.junction.arms.len()).map(|i| d.fit_arm(doc, &plan, i)).collect();
            if each.iter().all(|r| r.is_ok()) {
                return Ok((each.into_iter().map(|r| r.unwrap()).collect(), plan));
            }
            if each.iter().enumerate().all(|(i, r)| r.is_ok() || d.junction.arms[i].lanes.is_empty()) {
                return Err(each.into_iter().find_map(Result::err).unwrap());
            }
            for (i, r) in each.iter().enumerate() {
                if let Err(e) = r {
                    last = e.clone();
                    level[i] += 1;
                    let a = &mut d.junction.arms[i];
                    match level[i] {
                        1 if !a.lanes.is_empty() => (a.taper, a.hold) = (Some(a.taper.unwrap_or(10.0).min(6.0)), Some(a.hold.unwrap_or(2.0).min(0.5))),
                        _ => (a.lanes, a.taper, a.hold) = (Vec::new(), None, None),
                    }
                }
            }
        }
        Err(last)
    }

    /// The street model built: every street laid as its fitted axis (one road, tangent-continuous,
    /// never snapped to anything near), plates where three or more streets meet at a model node,
    /// streets of one node joined, paths laid and linked where they meet. One undo step.
    pub fn build_streets(&mut self, assets: &mut Assets, net: &crate::street_model::Network, types: &StreetTypes) -> StreetReport {
        let mut rep = StreetReport::default();
        let t0 = Instant::now();
        let files: Vec<String> = types.road.iter().flat_map(|t| [t.0.clone(), t.1.clone()]).chain([types.path.clone()]).chain(types.choices.iter().map(|c| c.file.clone())).filter(|f| !f.is_empty()).collect();
        for f in &files {
            while assets.spline(f).is_none() && !assets.spline_failed(f) && t0.elapsed().as_secs() < 20 {
                assets.poll();
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let Some(doc) = self.doc.as_ref() else { return rep };
        self.history.begin(tr("Streets from the street model", "Улицы по модели улиц"));
        let keys: Vec<TileKey> = doc.tiles.keys().copied().collect();
        for k in keys {
            self.history.touch_tile(doc, k);
        }
        self.history.touch_global(doc);
        // the axis kept within the map: pieces outside left out, the one across the edge cut there
        let inside = |doc: &Document, p: DVec2| doc.tiles.contains_key(&tile_of(p));
        let mut at_node: std::collections::HashMap<usize, Vec<(TileKey, i64, bool)>> = Default::default();
        // (where each end was laid: a spline cut back at its other end is made anew with another
        // IDCode, and its end here is then found again by its place)
        let mut end_pos: std::collections::HashMap<(TileKey, i64, bool), (DVec2, f64)> = Default::default();
        let mut made_types: std::collections::HashSet<String> = Default::default();
        let mut laid: Vec<(usize, Vec<(TileKey, i64)>, f64, f64)> = Vec::new(); // street, splines, length, half
        // each street's type first (a merge lays its slip road by both roads' widths)
        let mut typ: Vec<Option<(String, f64)>> = vec![None; net.streets.len()];
        for (si, s) in net.streets.iter().enumerate() {
            let (two, one) = &types.road[s.class.min(2) as usize];
            let made_type = match (&types.make, &self.content_dir) {
                (Some((asph, pave)), Some(content)) => {
                    let mut spec = crate::street_model::road_spec(s, asph, pave);
                    if types.unmarked.contains(&si) {
                        spec.markings.clear();
                        spec.name.push_str("_unmarked");
                    }
                    let rel = format!("Splines\\openMapper\\{}.sli", spec.file_stem());
                    if !made_types.contains(&rel) {
                        match spec.write(content) {
                            Ok(r) => {
                                made_types.insert(r.clone());
                                let t1 = Instant::now();
                                while assets.spline(&r).is_none() && !assets.spline_failed(&r) && t1.elapsed().as_secs() < 10 {
                                    assets.poll();
                                    std::thread::sleep(std::time::Duration::from_millis(10));
                                }
                            }
                            Err(e) => rep.skipped.push(format!("type {}: {e}", spec.name)),
                        }
                    }
                    made_types.contains(&rel).then_some(rel)
                }
                _ => None,
            };
            let picked = made_type.or_else(|| crate::street_model::choose(s, &types.choices).map(|c| c.file.clone()));
            let fallback = if s.oneway { one.clone() } else { two.clone() };
            let rel = &picked.unwrap_or(fallback);
            let Some(model) = assets.spline(rel) else { rep.skipped.push(format!("no type {rel}")); continue };
            typ[si] = Some((rel.clone(), model.half_width as f64));
        }
        let plans = merge_plans(net, &typ, assets);
        rep.merges_found = net.merges.len();
        // (slip roads' ends laid alongside the main road: street and end -> where, which way)
        let mut slip: std::collections::HashMap<(usize, bool), (DVec2, f64, f64)> = Default::default();
        for p in &plans {
            slip.insert((p.m.ramp, !p.m.diverge), (p.at, p.heading, p.approach));
        }
        let mut slip_failed: std::collections::HashSet<usize> = Default::default();
        // (one height for each node, for every street meeting there: from the design where it
        // takes a road there off the ground, else the ground. Each street is then laid from its
        // node's height, coming to its own profile no steeper than 6 %)
        let mut node_z: std::collections::HashMap<usize, f64> = Default::default();
        if let (Some(d), Some(doc)) = (types.heights.as_ref().filter(|h| !h.is_empty()), self.doc.as_ref()) {
            let mut acc: std::collections::HashMap<usize, (f64, usize)> = Default::default();
            for (si, st) in net.streets.iter().enumerate() {
                if typ[si].is_none() || st.axis.len() < 2 {
                    continue;
                }
                for (k, at_end) in [(0usize, false), (1usize, true)] {
                    let n = st.ends[k];
                    let p = net.nodes[n];
                    let h = roads::heading_of(net.way_at(si, at_end, 10.0));
                    if let Some(z) = d.at_on(p, h, &st.ways).filter(|z| (z - doc.ground(p)).abs() > 0.05) {
                        let e = acc.entry(n).or_insert((0.0, 0));
                        e.0 += z;
                        e.1 += 1;
                    }
                }
            }
            node_z = acc.into_iter().map(|(n, (z, c))| (n, z / c as f64)).collect();
        }
        // (the ends of the merges' roads: street and end -> the spline end laid there)
        let mut merge_end: std::collections::HashMap<(usize, bool), (TileKey, i64, bool)> = Default::default();
        // (each end laid at a node: its street's class and its type's half width)
        let mut end_info: std::collections::HashMap<(TileKey, i64, bool), (u8, f64)> = Default::default();
        // (the ends of the streets of a roundabout too big to be a ring: its traffic goes first)
        let mut ring_end: std::collections::HashSet<(TileKey, i64, bool)> = Default::default();
        // (and of every street: divided, one-way)
        let mut end_kind: std::collections::HashMap<(TileKey, i64, bool), (bool, bool)> = Default::default();
        let mut marked_ends = std::collections::HashSet::new();
        // (each end's street class: 0 main, 1 street, 2 service)
        let mut end_class: std::collections::HashMap<(TileKey, i64, bool), u8> = Default::default();
        let merge_arm: std::collections::HashSet<(usize, bool)> = plans.iter().flat_map(|p| [(p.m.main_in, true), (p.m.main_out, false), (p.m.ramp, !p.m.diverge)]).collect();
        for (si, s) in net.streets.iter().enumerate() {
            let Some((rel, half)) = typ[si].clone() else { continue };
            let rel = &rel;
            // (the axis runs exactly from node to node: whatever moved its ends a little, the
            // imagery's shifts, the joints' smoothing, an end off its node is an end left free)
            let mut axis = s.axis.clone();
            if axis.len() >= 2 {
                let n = axis.len();
                axis[0] = net.nodes[s.ends[0]];
                axis[n - 1] = net.nodes[s.ends[1]];
            }
            let mut segs = crate::street_model::fit_road(&axis, s.class, half);
            // (a slip road's end at a merge: brought alongside the main road, edge to edge)
            let ends_to = [slip.get(&(si, false)).copied(), slip.get(&(si, true)).copied()];
            if ends_to.iter().any(|e| e.is_some()) {
                match slip_axis(&axis, s.class, ends_to) {
                    Some(g) => segs = g,
                    None => {
                        slip_failed.insert(si);
                    }
                }
            }
            let target = |at_end: bool| -> DVec2 {
                match (slip_failed.contains(&si), ends_to[at_end as usize]) {
                    (false, Some((p, _, _))) => p,
                    _ => net.nodes[s.ends[at_end as usize]],
                }
            };
            let Some(doc) = self.doc.as_ref() else { break };
            let runs = map_runs(&segs, |p| inside(doc, p));
            for run in runs {
                let Some(doc) = self.doc.as_ref() else { break };
                // (where the design takes the road off the ground, it is laid at the designed
                // heights in pieces of 15 m, which follow its vertical curves)
                let design = types.heights.as_ref().filter(|h| !h.is_empty());
                let off = |p: DVec2, h: f64| design.and_then(|d| d.at_on(p, h, &s.ways)).filter(|z| (z - doc.ground(p)).abs() > 0.05);
                let (r0, r1) = (run[0].start, run.last().unwrap().end());
                let end_z = |at_end: bool, q: DVec2| -> Option<f64> {
                    let n = s.ends[at_end as usize];
                    if (q - net.nodes[n]).length() < 0.5 { node_z.get(&n).copied() } else { None }
                };
                let (nz0, nz1) = (end_z(false, r0), end_z(true, r1));
                let leaves = design.is_some() && (nz0.is_some() || nz1.is_some() || run.iter().any(|g| (0..=4).any(|k| { let d = g.length * k as f64 / 4.0; off(g.point(d), g.heading_at(d)).is_some() })));
                let mut pieces = roads::split(&run, if leaves { 15.0 } else { 50.0 });
                let mut zebra = None;
                if let (Some(points), Some((asph, pave)), Some(content)) = (types.midblock.get(&si), &types.make, &self.content_dir) {
                    let (split, painted) = crossing_pieces(&pieces, points, s.width * 0.5 + 1.5);
                    if !painted.is_empty() && made_types.contains(rel) {
                        let mut spec = crate::street_model::road_spec(s, asph, pave);
                        spec.name.push_str("_zebra");
                        spec.markings = zebra_lines(&spec);
                        let file = format!("Splines\\openMapper\\{}.sli", spec.file_stem());
                        if !made_types.contains(&file) {
                            match spec.write(content) {
                                Ok(name) => { made_types.insert(name); }
                                Err(e) => rep.skipped.push(format!("crossing {}: {e}", spec.name)),
                            }
                        }
                        if made_types.contains(&file) {
                            pieces = split;
                            zebra = Some((file, painted));
                        }
                    }
                }
                let (q0, q1) = (pieces[0].start, pieces.last().unwrap().end());
                let (z0, z1) = (doc.ground(q0), doc.ground(q1));
                let given = leaves.then(|| {
                    let mut at: Vec<(DVec2, f64)> = pieces.iter().map(|g| (g.start, g.heading)).collect();
                    at.push((q1, pieces.last().unwrap().end_heading()));
                    let mut z: Vec<f64> = at.iter().map(|(p, h)| off(*p, *h).unwrap_or_else(|| doc.ground(*p))).collect();
                    let mut s = vec![0.0];
                    for g in &pieces {
                        s.push(s.last().unwrap() + g.length);
                    }
                    // (from the nodes' heights, no steeper than 6 % onto its own profile; between
                    // two nodes too far apart in height for that, straight from the one to the other)
                    let total = *s.last().unwrap();
                    for i in 0..z.len() {
                        let (mut lo, mut hi) = (f64::MIN, f64::MAX);
                        if let Some(a) = nz0 {
                            lo = lo.max(a - 0.06 * s[i]);
                            hi = hi.min(a + 0.06 * s[i]);
                        }
                        if let Some(b) = nz1 {
                            lo = lo.max(b - 0.06 * (total - s[i]));
                            hi = hi.min(b + 0.06 * (total - s[i]));
                        }
                        z[i] = if lo <= hi {
                            z[i].clamp(lo, hi)
                        } else {
                            let (a, b) = (nz0.unwrap_or(z[i]), nz1.unwrap_or(z[i]));
                            a + (b - a) * s[i] / total.max(0.01)
                        };
                    }
                    let n = z.len();
                    (0..n).map(|i| {
                        let (a, b) = (i.saturating_sub(1), (i + 1).min(n - 1));
                        let g = if b > a { (z[b] - z[a]) / (s[b] - s[a]).max(0.1) * 100.0 } else { 0.0 };
                        (z[i], g.clamp(-8.0, 8.0))
                    }).collect::<Vec<(f64, f64)>>()
                });
                let start = Anchor { pos: DVec3::new(q0.x, q0.y, z0), heading: pieces[0].heading, ..Default::default() };
                let Some(made) = self.lay_road_with(assets, rel, &pieces, z0, z1, start, None, half, given) else { continue };
                if let (Some((file, painted)), Some(doc)) = (zebra, self.doc.as_mut()) {
                    if made.len() == pieces.len() {
                        for i in painted {
                            let (k, id) = made[i];
                            if let Some(t) = doc.tiles.get_mut(&k) {
                                if let Some(sp) = t.tile.splines.iter_mut().find(|sp| sp.id == id) {
                                    sp.file = file.clone();
                                    t.touch_content();
                                }
                            }
                        }
                    }
                }
                rep.streets += 1;
                rep.pieces += made.len();
                laid.push((si, made.clone(), pieces.iter().map(|g| g.length).sum(), half));
                let Some(doc) = self.doc.as_ref() else { break };
                // (an end is the street's at its node when the node is on the map and the laid
                // road reaches it)
                let node_in = |n: usize| inside(doc, net.nodes[n]);
                if let Some(f) = made.first().filter(|_| node_in(s.ends[0]) && (q0 - target(false)).length() < 0.5) {
                    if merge_arm.contains(&(si, false)) {
                        merge_end.insert((si, false), (f.0, f.1, false));
                    } else {
                        at_node.entry(s.ends[0]).or_default().push((f.0, f.1, false));
                    }
                    end_pos.insert((f.0, f.1, false), (q0, pieces[0].heading));
                    end_info.insert((f.0, f.1, false), (s.class, half));
                    if s.ring {
                        ring_end.insert((f.0, f.1, false));
                    }
                    end_kind.insert((f.0, f.1, false), (s.median > 0.0, s.oneway));
                    end_class.insert((f.0, f.1, false), s.class);
                    if types.approaches.contains(&(si, false)) {
                        marked_ends.insert((f.0, f.1, false));
                    }
                }
                if let Some(l) = made.last().filter(|_| node_in(s.ends[1]) && (q1 - target(true)).length() < 0.5) {
                    if merge_arm.contains(&(si, true)) {
                        merge_end.insert((si, true), (l.0, l.1, true));
                    } else {
                        at_node.entry(s.ends[1]).or_default().push((l.0, l.1, true));
                    }
                    end_pos.insert((l.0, l.1, true), (q1, pieces.last().unwrap().end_heading()));
                    end_info.insert((l.0, l.1, true), (s.class, half));
                    if s.ring {
                        ring_end.insert((l.0, l.1, true));
                    }
                    end_kind.insert((l.0, l.1, true), (s.median > 0.0, s.oneway));
                    end_class.insert((l.0, l.1, true), s.class);
                    if types.approaches.contains(&(si, true)) {
                        marked_ends.insert((l.0, l.1, true));
                    }
                }
            }
        }
        // (the roads that ran onto a roundabout: their ends there are brought in to its ring
        // when it is laid, never made a junction of)
        let ring_at = |n: usize| -> Option<usize> {
            (net.degree(n) == 1).then(|| net.rings.iter().position(|r| (net.nodes[n] - r.centre).length() < r.radius.max(crate::roundabout::MIN_RADIUS) + crate::mapgen::roads::RING_GAP + 1.5)).flatten()
        };
        let mut ring_arms: Vec<Vec<(TileKey, i64, bool)>> = vec![Vec::new(); net.rings.len()];
        at_node.retain(|n, ends| match ring_at(*n) {
            Some(ri) => {
                ring_arms[ri].extend(ends.iter().copied());
                false
            }
            None => true,
        });
        // the merges: their three ends, or (a slip road that could not be laid alongside, an
        // end missing) an ordinary junction of what there is
        let mut merge_jobs: Vec<(Vec<(TileKey, i64, bool)>, Vec<f64>, usize)> = Vec::new();
        for p in &plans {
            let arms = [(p.m.main_in, true), (p.m.main_out, false), (p.m.ramp, !p.m.diverge)];
            let got: Vec<Option<(TileKey, i64, bool)>> = arms.iter().map(|a| merge_end.get(a).copied()).collect();
            if !slip_failed.contains(&p.m.ramp) && got.iter().all(|g| g.is_some()) {
                merge_jobs.push((got.into_iter().flatten().collect(), vec![p.lu, p.ld, 0.0], p.m.node));
            } else {
                at_node.entry(p.m.node).or_default().extend(got.into_iter().flatten());
                rep.skipped.push(format!("merge at ({:.1}, {:.1}) laid as a junction", net.nodes[p.m.node].x, net.nodes[p.m.node].y));
            }
        }
        let mut pavement = Vec::new();
        for (ends, backs, n) in merge_jobs {
            let Some(doc) = self.doc.as_ref() else { break };
            let ends: Vec<(TileKey, i64, bool)> = ends.iter().filter_map(|e| relocate_end(doc, *e, end_pos.get(e).copied())).collect();
            if ends.len() != 3 {
                rep.skipped.push(format!("merge at ({:.1}, {:.1}): {} of 3 ends found", net.nodes[n].x, net.nodes[n].y, ends.len()));
                continue;
            }
            let ask = PlateAsk { backs: Some(backs), ..Default::default() };
            match self.plate_collect(assets, &ends, &ask, Some(&mut pavement)) {
                Ok(true) => {
                    rep.merges += 1;
                    rep.merge_at.push([net.nodes[n].x, net.nodes[n].y]);
                }
                Ok(false) => {}
                Err(e) => rep.skipped.push(format!("merge at ({:.1}, {:.1}): {e}", net.nodes[n].x, net.nodes[n].y)),
            }
        }
        // junctions closer than two of them need: one complex junction. A street joining two
        // junction nodes and shorter than both their corners ask for is taken out and the nodes
        // are made one, with all the other arms.
        let mut root: Vec<usize> = (0..net.nodes.len()).collect();
        let mut gone: std::collections::HashSet<(TileKey, i64)> = Default::default();
        for (si, made, len, half) in &laid {
            let s = &net.streets[*si];
            let (a, b) = (s.ends[0], s.ends[1]);
            let deg = |n: usize| at_node.get(&n).map(|v| v.len()).unwrap_or(0);
            // (and only while the junction made of them stays compact: a plate grows with the
            // distance between the nodes it joins)
            // (never a roundabout's ring: made one junction, its pieces would be one plate)
            // Two separate driveways along the same street don't need a
            // shared plate. Keep the through segment (and its bus stops).
            let driveway_node = |n: usize| {
                let Some(ends) = at_node.get(&n) else { return false };
                let mut headings = ends.iter().filter(|e| end_info.get(e).is_some_and(|v| v.0 < 2))
                    .filter_map(|e| end_pos.get(e).map(|&(_,h)| roads::dir(h) * if e.2 { -1. } else { 1. }));
                let (Some(u),Some(v),None) = (headings.next(), headings.next(), headings.next()) else { return false };
                u.dot(v) < -0.97
            };
            if s.class < 2 && *len > 3. && driveway_node(a) && driveway_node(b) { continue; }
            // Short yard links often connect two parallel streets. Keep
            // them when their two kerbs and a connecting piece fit.
            let room = if s.class >= 2 {
                let reach = |n: usize| at_node.get(&n).into_iter().flatten()
                    .filter_map(|e| end_info.get(e).map(|v| v.1)).fold(*half, f64::max);
                (reach(a) + reach(b) + 3.).min(20.)
            } else { (2. * (half + 9.)).min(20.) };
            if a != b && !s.ring && deg(a) >= 3 && deg(b) >= 3 && (*len < room || close_forks(net, *si, *len)) {
                let (ra, rb) = (union_root(&mut root, a), union_root(&mut root, b));
                root[ra] = rb;
                gone.extend(made.iter().copied());
            }
        }
        // a small loop of service roads (a bus turning loop, a drive round a yard island, all
        // under 150 m round): one junction of its outer arms, its pieces taken out, the plate
        // then lies over the whole loop with its island, as such places are paved
        {
            let len_of: std::collections::HashMap<usize, f64> = laid.iter().map(|(si, _, len, _)| (*si, *len)).collect();
            let adj = |n: usize| -> Vec<(usize, usize, f64)> {
                laid.iter().filter_map(|(si, _, len, _)| {
                    let st = &net.streets[*si];
                    if st.class < 2 || st.ends[0] == st.ends[1] {
                        return None;
                    }
                    if st.ends[0] == n { Some((*si, st.ends[1], *len)) } else if st.ends[1] == n { Some((*si, st.ends[0], *len)) } else { None }
                }).collect()
            };
            let mut in_loop: std::collections::HashSet<usize> = Default::default();
            for (si, _, len, _) in &laid {
                let st = &net.streets[*si];
                if st.class < 2 || st.ends[0] == st.ends[1] || *len > 80.0 {
                    continue;
                }
                let (a, b) = (st.ends[0], st.ends[1]);
                // another way from b back to a, at most three streets, the loop under 150 m
                let mut stack: Vec<(usize, f64, Vec<usize>)> = vec![(b, *len, vec![*si])];
                while let Some((n, l, path)) = stack.pop() {
                    if n == a && path.len() >= 2 {
                        in_loop.extend(path.iter().copied());
                        continue;
                    }
                    if path.len() >= 4 {
                        continue;
                    }
                    for (sj, m, lj) in adj(n) {
                        if !path.contains(&sj) && l + lj < 150.0 {
                            let mut p2 = path.clone();
                            p2.push(sj);
                            stack.push((m, l + lj, p2));
                        }
                    }
                }
            }
            let _ = len_of;
            // (each loop taken as one junction only when three or more roads come in from outside:
            // a loop that is the end of a single drive stays as it is)
            let mut lr: Vec<usize> = (0..net.nodes.len()).collect();
            for si in &in_loop {
                let st = &net.streets[*si];
                let (ra, rb) = (union_root(&mut lr, st.ends[0]), union_root(&mut lr, st.ends[1]));
                if ra != rb {
                    lr[ra] = rb;
                }
            }
            let loop_streets: std::collections::HashSet<usize> = in_loop.clone();
            let mut outer: std::collections::HashMap<usize, usize> = Default::default();
            for (si, _, _, _) in &laid {
                if loop_streets.contains(si) {
                    continue;
                }
                let st = &net.streets[*si];
                for e in st.ends {
                    if loop_streets.iter().any(|l| net.streets[*l].ends.contains(&e)) {
                        *outer.entry(union_root(&mut lr, e)).or_default() += 1;
                    }
                }
            }
            // (and only a compact one: its nodes within 40 m of one another, a wider loop made one
            // plate spreads asphalt over the lawns between its roads)
            let mut spread: std::collections::HashMap<usize, (DVec2, DVec2)> = Default::default();
            for si in &in_loop {
                for e in net.streets[*si].ends {
                    let r = union_root(&mut lr, e);
                    let p = net.nodes[e];
                    let b = spread.entry(r).or_insert((p, p));
                    b.0 = b.0.min(p);
                    b.1 = b.1.max(p);
                }
            }
            for (si, made, _, _) in &laid {
                if in_loop.contains(si) {
                    let st = &net.streets[*si];
                    if outer.get(&union_root(&mut lr, st.ends[0])).copied().unwrap_or(0) < 3 {
                        continue;
                    }
                    if spread.get(&union_root(&mut lr, st.ends[0])).map(|b| (b.1 - b.0).length() > 38.0).unwrap_or(true) {
                        continue;
                    }
                    let (ra, rb) = (union_root(&mut root, st.ends[0]), union_root(&mut root, st.ends[1]));
                    if ra != rb {
                        root[ra] = rb;
                    }
                    gone.extend(made.iter().copied());
                    rep.loops_merged += 1;
                }
            }
        }
        if !gone.is_empty() {
            if let Some(doc) = self.doc.as_mut() {
                for (k, id) in &gone {
                    doc.delete_spline(*k, *id);
                }
            }
        }
        let mut merged: std::collections::HashMap<usize, Vec<(TileKey, i64, bool)>> = Default::default();
        for (n, v) in at_node.into_iter() {
            let r = union_root(&mut root, n);
            merged.entry(r).or_default().extend(v.into_iter().filter(|e| !gone.contains(&(e.0, e.1))));
        }
        // the nodes: plates where three or more meet, joints where two do
        let mut nodes: Vec<(usize, Vec<(TileKey, i64, bool)>)> = merged.into_iter().filter(|(_, v)| v.len() >= 2).collect();
        nodes.sort_by_key(|(n, _)| *n);
        // Hash map iteration must not decide which road gets a turn lane.
        for (_, ends) in &mut nodes {
            ends.sort_unstable();
        }
        // (a junction made of several nodes has lights when any of them asks for them)
        let lit: std::collections::HashSet<usize> = types.lights.iter().map(|&l| union_root(&mut root, l)).collect();
        // Leave clearance for the whole cluster when a driveway shares
        // a short link with a multi-arm junction.
        let complex: std::collections::HashSet<_> = nodes.iter().filter(|(_,v)| v.len()>=4).map(|(n,_)| *n).collect();
        let mut reserved = std::collections::HashSet::new();
        for (si,_,len,_) in &laid {
            if *len > 24. { continue; }
            let [a,b] = net.streets[*si].ends.map(|n| union_root(&mut root,n));
            if complex.contains(&a) {reserved.insert(b);}
            if complex.contains(&b) {reserved.insert(a);}
        }
        for (n, ends) in nodes {
            // (a street with both its ends in one junction lies inside it: taken out)
            let mut ends = ends;
            // (a long one (a turning loop leaving the junction and coming back to it) stays: its
            // two ends are two arms)
            let twice: Vec<(TileKey, i64)> = match self.doc.as_ref() {
                Some(doc) => ends.iter().filter(|e| ends.iter().filter(|o| (o.0, o.1) == (e.0, e.1)).count() > 1 && chain_length(doc, e.0, e.1, e.2) < 30.0).map(|e| (e.0, e.1)).collect(),
                None => Vec::new(),
            };
            if !twice.is_empty() {
                if let Some(doc) = self.doc.as_mut() {
                    for (k, id) in &twice {
                        doc.delete_spline(*k, *id);
                    }
                }
                ends.retain(|e| !twice.contains(&(e.0, e.1)));
            }
            // (drives and yard roads coming into a street that goes on through: each ends at the
            // street's outer edge, as a drive meets a kerb, and the street is joined straight on,
            // with no plate)
            let class_of = |e: &(TileKey, i64, bool)| end_info.get(e).map(|x| x.0).unwrap_or(1);
            let road: Vec<(TileKey, i64, bool)> = ends.iter().filter(|e| class_of(e) < 2).copied().collect();
            let drives: Vec<(TileKey, i64, bool)> = ends.iter().filter(|e| class_of(e) >= 2).copied().collect();
            // Only bypass a junction with a continuous, constant-width
            // through street. Two staggered ends need a plate, not a long
            // S-bend replacing part of the neighbouring roads.
            let outward = |e: &(TileKey, i64, bool)| {
                end_pos.get(e).map(|&(p, h)| (p, roads::dir(h) * if e.2 { -1. } else { 1. }))
            };
            let width = |e: &(TileKey, i64, bool)| end_info.get(e).map_or(0., |v| v.1);
            let mut best = None;
            if ends.len() >= 3 && (road.is_empty() || road.len() == 2) && !drives.is_empty() {
                for (i,a) in ends.iter().enumerate() {
                    for b in &ends[i+1..] {
                        if !road.is_empty() && (class_of(a) >= 2 || class_of(b) >= 2) { continue; }
                        let (Some((p,u)), Some((q,v))) = (outward(a), outward(b)) else { continue };
                        let dot = u.dot(v);
                        if dot > -0.97 || p.distance(q) > 0.5 || (width(a)-width(b)).abs() >= 0.25 { continue; }
                        let dir = (u-v).normalize_or_zero();
                        let mut trims = Vec::new();
                        for e in &ends {
                            if e == a || e == b { continue; }
                            let Some((origin, axis)) = outward(e) else { break };
                            let sine = dir.perp_dot(axis).abs();
                            if sine < 0.6 || origin.distance(p) > 0.5 { break; }
                            // The outside corner, not just the drive centre,
                            // must reach the far edge of the sidewalk.
                            let back = (width(a).max(width(b)) + width(e)*dir.dot(axis).abs()) / sine;
                            trims.push((*e, back));
                        }
                        if trims.len()+2 == ends.len() && best.as_ref().is_none_or(|(d,_,_)| dot < *d) {
                            best = Some((dot, vec![*a,*b], trims));
                        }
                    }
                }
            }
            if let Some((_, through, trims)) = best {
                // Join a driveway across the sidewalk with a rounded mouth.
                // Keep the kerb cut fallback for tightly spaced driveways.
                if let Some(roots) = types.templates.as_ref().filter(|_| ends.len() == 3 && !reserved.contains(&n)) {
                    let doc = self.doc.as_ref().unwrap();
                    let located: Vec<_> = ends.iter().filter_map(|e| relocate_end(doc, *e, end_pos.get(e).copied())).collect();
                    if located.len() == 3 && located.iter().all(|&(k,id,end)| chain_length(doc,k,id,end) >= 11. && chain_length(doc,k,id,end) > 2. * width(&through[0]) + 3.) {
                        let on: Vec<_> = ends.iter().enumerate().filter_map(|(i,e)| marked_ends.contains(e).then_some(i)).collect();
                        let ask = PlateAsk {
                            priority: Some(ends.iter().map(|e| through.contains(e)).collect()),
                            crossings: (!on.is_empty()).then_some(on),
                            lights: lit.contains(&n).then_some(true),
                            ..Default::default()
                        };
                        let lengths: Vec<_> = located.iter().map(|&(k,id,end)| chain_length(doc,k,id,end)).collect();
                        let tight = lengths.iter().any(|&l| l < 16.);
                        let square = outward(&through[0]).zip(outward(&trims[0].0)).is_some_and(|((_,u),(_,v))| u.dot(v).abs()<0.18);
                        let built = if tight && !square { false } else if tight {
                            let backs: Vec<_> = ends.iter().zip(&lengths).map(|(e,l)| {
                                let other = if through.contains(e) { trims[0].0 } else { through[0] };
                                (width(&other) + 1.8).min(l * 0.48)
                            }).collect();
                            let compact = PlateAsk { backs: Some(backs), ..ask.clone() };
                            self.plate_collect(assets, &located, &compact, Some(&mut pavement)) == Ok(true)
                        } else {
                            self.template_junction(assets, roots, &located, &ask, net.nodes[n], &mut pavement, true).is_ok()
                        };
                        if built {
                            rep.plates += 1;
                            rep.templates += usize::from(!tight);
                            rep.lit += usize::from(ask.lights == Some(true));
                            continue;
                        }
                    }
                }
                if let Some(doc) = self.doc.as_mut() {
                    for (e, distance) in trims {
                        let Some((k,id,end)) = relocate_end(doc, e, end_pos.get(&e).copied()) else { continue };
                        let back = distance.min(chain_length(doc,k,id,end) - 0.55);
                        if back > 0.5 { doc.trim(k,id,end,back); }
                        rep.drives += 1;
                    }
                }
                ends = through;
            }
            let Some(doc) = self.doc.as_ref() else { break };
            let marked: Vec<_> = ends.iter().filter(|e| marked_ends.contains(*e))
                .filter_map(|e| relocate_end(doc, *e, end_pos.get(e).copied())).collect();
            let located: Vec<((TileKey, i64, bool), bool, (bool, bool), Option<u8>)> = ends.iter().filter_map(|e| relocate_end(doc, *e, end_pos.get(e).copied()).map(|r| (r, ring_end.contains(e), end_kind.get(e).copied().unwrap_or((false, false)), end_class.get(e).copied()))).fold(Vec::new(), |mut v, e| { if !v.iter().any(|x| x.0 == e.0) { v.push(e) } v });
            let ends: Vec<(TileKey, i64, bool)> = located.iter().map(|x| x.0).collect();
            // (on a roundabout's streets the ring goes first, the roads coming in give way)
            let on_ring: Vec<bool> = located.iter().map(|x| x.1).collect();
            // (a divided road parting into its two carriageways, or made of them: their traffic
            // never crosses, nobody stops)
            let parting = ends.len() == 3 && located.iter().filter(|x| x.2 .0).count() == 1 && located.iter().filter(|x| !x.2 .0 && x.2 .1).count() == 2;
            let priority = if parting {
                Some(vec![true; ends.len()])
            } else {
                (ends.len() >= 3 && on_ring.iter().filter(|r| **r).count() >= 2 && on_ring.iter().any(|r| !*r)).then_some(on_ring)
            };
            // (else the main road's two ends going first: the only two of the highest class)
            let priority = priority.or_else(|| {
                let cls: Vec<Option<u8>> = located.iter().map(|x| x.3).collect();
                let top = cls.iter().flatten().min().copied()?;
                (ends.len() >= 3 && cls.iter().all(|c| c.is_some()) && cls.iter().filter(|c| **c == Some(top)).count() == 2).then(|| cls.iter().map(|c| *c == Some(top)).collect())
            });
            if ends.len() < 2 {
                continue;
            }
            let on: Vec<_> = ends.iter().enumerate().filter_map(|(i, e)| marked.contains(e).then_some(i)).collect();
            let crossings = (ends.len() >= 3 && !on.is_empty()).then_some(on);
            let ask = PlateAsk { lights: (ends.len() >= 3 && lit.contains(&n)).then_some(true), crossings, priority, ..Default::default() };
            // (a junction of a standard shape where it fits; a plate to the roads' ends where not)
            if let Some(roots) = types.templates.as_ref().filter(|_| ends.len() >= 3 && !parting) {
                // (a mini roundabout where OSM has one)
                if types.minis.iter().any(|m| (*m - net.nodes[n]).length() < 1.0) {
                    let ring = crate::street_model::Ring { centre: net.nodes[n], radius: 5.0, class: 0, lanes: 1, ways: Vec::new() };
                    match self.template_roundabout(assets, roots, &ring, &ends, &types.crossings) {
                        Ok(()) => {
                            rep.rings += 1;
                            rep.plates += 1;
                            rep.templates += 1;
                            continue;
                        }
                        Err(e) => rep.not_templates.push(format!("mini roundabout ({:.0}, {:.0}): {e}", net.nodes[n].x, net.nodes[n].y)),
                    }
                }
                match self.template_junction(assets, roots, &ends, &ask, net.nodes[n], &mut pavement, false) {
                    Ok(()) => {
                        rep.plates += 1;
                        rep.templates += 1;
                        if ask.lights == Some(true) {
                            rep.lit += 1;
                        }
                        continue;
                    }
                    Err(e) => rep.not_templates.push(format!("({:.0}, {:.0}): {e}", net.nodes[n].x, net.nodes[n].y)),
                }
            }
            match self.plate_collect(assets, &ends, &ask, Some(&mut pavement)) {
                Ok(true) => if ends.len() >= 3 {
                    rep.plates += 1;
                    if ask.lights == Some(true) {
                        rep.lit += 1;
                    }
                } else { rep.joined += 1 },
                Ok(false) => {}
                Err(e) => rep.skipped.push(format!("node ({:.1}, {:.1}), {} ends: {e}", net.nodes[n].x, net.nodes[n].y, ends.len())),
            }
        }
        // the roundabouts: each ring of its own one-way type, the roads that ran onto it brought in
        for (ri, ring) in net.rings.iter().enumerate() {
            let st = crate::street_model::Street {
                ways: Vec::new(),
                name: String::new(),
                class: ring.class,
                oneway: true,
                median: 0.0,
                width: ring.lanes as f64 * crate::mapgen::roads::LANE,
                // (a narrow kerb round the island, the sidewalk outside)
                sidewalk: if self.doc.as_ref().map(|d| d.global.left_hand_traffic).unwrap_or(false) { [Some(2.5), Some(1.5)] } else { [Some(1.5), Some(2.5)] },
                axis: Vec::new(),
                ends: [0, 0],
                link: false,
                lanes: Some((ring.lanes, 0)),
                ring: true,
            };
            let rel = match (&types.make, &self.content_dir) {
                (Some((asph, pave)), Some(content)) => {
                    let spec = crate::street_model::road_spec(&st, asph, pave);
                    let rel = format!("Splines\\openMapper\\{}.sli", spec.file_stem());
                    if !made_types.contains(&rel) {
                        if let Ok(r) = spec.write(content) {
                            made_types.insert(r.clone());
                            let t1 = Instant::now();
                            while assets.spline(&r).is_none() && !assets.spline_failed(&r) && t1.elapsed().as_secs() < 10 {
                                assets.poll();
                                std::thread::sleep(std::time::Duration::from_millis(10));
                            }
                        }
                    }
                    made_types.contains(&rel).then_some(rel)
                }
                _ => None,
            }
            .or_else(|| Some(types.road[ring.class.min(2) as usize].1.clone()).filter(|f| !f.is_empty()));
            let Some((rel, half)) = rel.and_then(|r| Some((r.clone(), assets.spline(&r)?.half_width as f64))) else {
                rep.skipped.push(format!("roundabout at ({:.0}, {:.0}): no road type", ring.centre.x, ring.centre.y));
                continue;
            };
            let arms: Vec<(TileKey, i64, bool)> = match self.doc.as_ref() {
                Some(doc) => ring_arms[ri].iter().filter_map(|e| relocate_end(doc, *e, end_pos.get(e).copied())).collect(),
                None => break,
            };
            // (a roundabout of a standard size where it fits; the ring laid of splines where not)
            if let Some(roots) = types.templates.as_ref() {
                match self.template_roundabout(assets, roots, ring, &arms, &types.crossings) {
                    Ok(()) => {
                        rep.rings += 1;
                        rep.plates += 1;
                        rep.templates += 1;
                        continue;
                    }
                    Err(e) => rep.not_templates.push(format!("roundabout ({:.0}, {:.0}): {e}", ring.centre.x, ring.centre.y)),
                }
            }
            match self.lay_ring(assets, ring, &rel, half, &arms) {
                Ok(n) => {
                    rep.rings += 1;
                    rep.plates += n;
                }
                Err(e) => rep.skipped.push(format!("roundabout at ({:.0}, {:.0}): {e}", ring.centre.x, ring.centre.y)),
            }
        }
        rep.cover = PlateCover::new(&pavement, 0.25);
        // the paths: the path network's pieces, plates where three or more meet, joints where two do
        if let Some(pm) = assets.spline(&types.path) {
            let half = pm.half_width as f64;
            // The final splines may have moved since the path network was
            // planned. A path junction needs its whole mouth clear of them.
            let mut ribbons = Vec::new();
            if let Some(doc) = &self.doc {
                for (&k, tile) in &doc.tiles {
                    for sp in &tile.tile.splines {
                        if sp.deleted || !sp.file.contains("MN2018") { continue; }
                        let Some(model) = assets.spline(&sp.file) else { continue };
                        let curve = omsi_geometry::SplineCurve::from_map(sp, tile_origin(k));
                        let n = (sp.length / 4.).ceil().max(1.) as usize;
                        let edge = |i: usize| {
                            let t = sp.length * i as f64 / n as f64;
                            let q = curve.point_at(t).truncate();
                            let offset = roads::right(curve.heading_at(t)) * model.half_width as f64;
                            [q-offset, q+offset]
                        };
                        let mut prev = edge(0);
                        for i in 1..=n {
                            let next = edge(i);
                            ribbons.extend([[prev[0],prev[1],next[0]], [prev[1],next[1],next[0]]]);
                            prev = next;
                        }
                    }
                }
            }
            ribbons.extend_from_slice(&pavement);
            let mouths = PlateCover::new(&ribbons, half);
            let mut at_pnode: std::collections::HashMap<usize, Vec<(TileKey, i64, bool)>> = Default::default();
            for (p, ab) in &net.path_edges {
                // (across a car park or a paved yard people walk anywhere: no path laid there)
                let samples: Vec<DVec2> = p.windows(2).flat_map(|w| { let n = ((w[1] - w[0]).length().ceil() as usize).max(1); (0..n).map(move |i| w[0] + (w[1] - w[0]) * (i as f64 / n as f64)) }).collect();
                let paved = samples.iter().filter(|q| types.paved.iter().any(|a| crate::ed_author::inside_ring(a, **q))).count();
                if !samples.is_empty() && paved * 10 >= samples.len() * 6 {
                    rep.skipped.push(format!("path across paving at ({:.0}, {:.0}) left out", p[0].x, p[0].y));
                    continue;
                }
                let segs = crate::street_model::fit_g1(p, 3);
                let Some(doc) = self.doc.as_ref() else { break };
                for segs in clipped_runs(&segs, 0.75, |q| inside(doc, q) && !rep.cover.contains(q)) {
                    let Some(doc) = self.doc.as_ref() else { break };
                    let pieces = roads::split(&segs, 50.0);
                    let (q0, q1) = (pieces[0].start, pieces.last().unwrap().end());
                    let (z0, z1) = (doc.ground(q0), doc.ground(q1));
                    let start = Anchor { pos: DVec3::new(q0.x, q0.y, z0), heading: pieces[0].heading, ..Default::default() };
                    if let Some(made) = self.lay_road(assets, &types.path, &pieces, z0, z1, start, None, half) {
                        rep.paths += 1;
                        if let (Some(f), Some(l)) = (made.first(), made.last()) {
                            if q0.distance(p[0]) < 0.05 { at_pnode.entry(ab[0]).or_default().push((f.0, f.1, false)); }
                            if q1.distance(*p.last().unwrap()) < 0.05 { at_pnode.entry(ab[1]).or_default().push((l.0, l.1, true)); }
                            end_pos.insert((f.0, f.1, false), (q0, pieces[0].heading));
                            end_pos.insert((l.0, l.1, true), (q1, pieces.last().unwrap().end_heading()));
                        }
                    }
                }
            }
            let mut pn: Vec<(usize, Vec<(TileKey, i64, bool)>)> = at_pnode.into_iter().filter(|(_, v)| v.len() >= 2).collect();
            pn.sort_by_key(|(n, _)| *n);
            for (n, ends) in pn {
                if mouths.contains(net.path_nodes[n]) { continue; }
                let Some(doc) = self.doc.as_ref() else { break };
                let ends: Vec<(TileKey, i64, bool)> = ends.iter().filter_map(|e| relocate_end(doc, *e, end_pos.get(e).copied())).fold(Vec::new(), |mut v, e| { if !v.contains(&e) { v.push(e) } v });
                if ends.len() < 2 {
                    continue;
                }
                match self.plate_from_ends(assets, &ends) {
                    Ok(true) => if ends.len() >= 3 { rep.plates += 1 } else { rep.joined += 1 },
                    Ok(false) => {}
                    Err(e) => rep.skipped.push(format!("path node ({:.1}, {:.1}): {e}", net.path_nodes[n].x, net.path_nodes[n].y)),
                }
            }
        }
        // hardstanding: an apron where a street ends with nothing there (a yard drive ends on a
        // paved place, never in the grass), and the paved areas given
        {
            let mut polys: Vec<Vec<DVec2>> = types.paved.clone();
            rep.paved = polys.len();
            if let Some(doc) = self.doc.as_ref() {
                for (si, s) in net.streets.iter().enumerate() {
                    for (end, n) in [(0usize, s.ends[0]), (1usize, s.ends[1])] {
                        if net.degree(n) != 1 || !inside(doc, net.nodes[n]) || ring_at(n).is_some() {
                            continue;
                        }
                        // (the axis's last stretch: which way the street runs out there)
                        let ax = &s.axis;
                        let (p, q) = if end == 0 { (ax[0], ax[1.min(ax.len() - 1)]) } else { (ax[ax.len() - 1], ax[ax.len().saturating_sub(2)]) };
                        let d = (p - q).normalize_or_zero();
                        if d == DVec2::ZERO {
                            continue;
                        }
                        // (a turning head: a disc round the end, a little beyond it, not a slab)
                        let rr = (s.width * 0.5 + 1.5).max(4.5);
                        let c = p + d * (rr * 0.5);
                        polys.push((0..24).map(|k| { let t = k as f64 / 24.0 * std::f64::consts::TAU; c + DVec2::new(t.cos(), t.sin()) * rr }).collect());
                        rep.aprons += 1;
                        let _ = si;
                    }
                }
            }
            rep.hardstanding = polys.iter().map(|p| p.iter().map(|q| [(q.x * 100.0).round() / 100.0, (q.y * 100.0).round() / 100.0]).collect()).collect();
            if let Some(doc) = self.doc.as_mut() {
                if let Some(layer) = types.apron {
                    if let Err(e) = crate::ed_author::paint_areas_in(doc, layer, &polys, 1.5, false) {
                        rep.skipped.push(format!("aprons: {e}"));
                    }
                }
                // (no tree grows on the paving)
                for (k, t) in doc.tiles.iter_mut() {
                    let org = tile_origin(*k);
                    let before = t.tile.objects.len();
                    t.tile.objects.retain(|o| !(crate::street_check::is_tree_file(&o.file) && polys.iter().any(|p| crate::ed_author::inside_ring(p, org + DVec2::new(o.pos[0], o.pos[1])))));
                    if t.tile.objects.len() != before {
                        rep.trees_off_paving += before - t.tile.objects.len();
                        t.touch_content();
                    }
                }
            }
        }
        self.finish_step();
        rep
    }
}

/// The same road profile, with longitudinal white bars across each carriageway.
pub(super) fn zebra_lines(spec: &crate::road_maker::RoadSpec) -> Vec<crate::road_maker::Marking> {
    let half = spec.roadway_width() * 0.5;
    let mid = spec.median_width() * 0.5;
    let mut lines = Vec::new();
    let mut bars = |a: f32, b: f32| {
        let count = (b - a).floor() as usize;
        for i in 0..count {
            let x = (a + b) * 0.5 + i as f32 - (count - 1) as f32 * 0.5;
            lines.push(crate::road_maker::Marking { x, width: 0.5, ..Default::default() });
        }
    };
    if mid > 0.0 {
        bars(-half, spec.centerline() - mid);
        bars(spec.centerline() + mid, half);
    } else {
        bars(-half, half);
    }
    lines
}

/// Locate crossings by distance along the fitted road. Cut at both paint edges,
/// retaining the original curves and any joints inside the crossing.
pub(super) fn crossing_pieces(pieces: &[Seg], points: &[DVec2], tolerance: f64) -> (Vec<Seg>, Vec<usize>) {
    let length = roads::total_length(pieces);
    let mut centres = Vec::<f64>::new();
    for &p in points {
        let mut base = 0.0;
        let mut best = (tolerance, 0.0);
        for g in pieces {
            let steps = (g.length / 2.0).ceil().max(1.0) as usize;
            let step = g.length / steps as f64;
            for i in 0..steps {
                let start = i as f64 * step;
                let a = g.point(start);
                let d = g.point(start + step) - a;
                let t = ((p - a).dot(d) / d.length_squared().max(1e-9)).clamp(0.0, 1.0);
                let dist = p.distance(a + d * t);
                if dist < best.0 {
                    best = (dist, base + start + step * t);
                }
            }
            base += g.length;
        }
        if best.1 >= 2.5 && best.1 <= length - 2.5 && centres.iter().all(|c| (best.1 - c).abs() > 4.0) {
            centres.push(best.1);
        }
    }
    centres.sort_by(f64::total_cmp);
    let mut out = Vec::new();
    let mut painted = Vec::new();
    let mut base = 0.0;
    for g in pieces {
        let mut from = 0.0;
        for to in centres.iter().flat_map(|c| [c - 1.75 - base, c + 1.75 - base])
            .filter(|t| *t >= 0.25 && *t <= g.length - 0.25).chain([g.length]) {
            let mid = base + (from + to) * 0.5;
            if centres.iter().any(|c| (mid - c).abs() <= 1.75) {
                painted.push(out.len());
            }
            out.push(g.piece(from, to));
            from = to;
        }
        base += g.length;
    }
    (out, painted)
}

#[test]
fn zebra_spans_a_joint_on_a_curve_without_changing_the_road() {
    let arc = Seg { start: DVec2::ZERO, heading: 20.0, length: 60.0, radius: 80.0 };
    let p = arc.point(30.0);
    let (out, painted) = crossing_pieces(&[arc.piece(0.0, 30.0), arc.piece(30.0, 60.0)], &[p, p, p + DVec2::splat(90.0)], 4.0);
    assert_eq!(painted, [1, 2]);
    assert!((out[1].length + out[2].length - 3.5).abs() < 1e-6);
    assert!(out.last().unwrap().end().distance(arc.end()) < 1e-6);
    assert!(out.windows(2).all(|w| w[0].end().distance(w[1].start) < 1e-6));
}

#[test]
fn path_crossing_a_plate_keeps_both_outside_runs() {
    let [a,b,c,d] = [(-6.,-3.),(6.,-3.),(6.,3.),(-6.,3.)].map(|(x,y)| DVec2::new(x,y));
    let cover = PlateCover::new(&[[a,b,c],[a,d,c]], 1.);
    let path = Seg { start: DVec2::new(0.,-12.), heading: 0., length: 24., radius: 0. };
    let runs = clipped_runs(&[path], 0.75, |p| !cover.contains(p));
    assert_eq!(runs.len(), 2);
    assert!((runs[0][0].end().y + 4.1).abs() < 0.01);
    assert!((runs[1][0].start.y - 4.1).abs() < 0.01);
}
