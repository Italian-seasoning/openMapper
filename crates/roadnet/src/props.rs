//! Stage G — street furniture and greenery placed on the finished design: street lamps along
//! the sidewalks, trees in the verges, OSM's own benches, bins, bollards… turned to their
//! street; trees sown in woods and parks only where nothing else is (the roads with their
//! sidewalks, junctions, paths, buildings, water).
//!
//! Owner: the furniture agent. See `docs/roadnet.md` for the contract.
//!
//! Everything roadside is placed by *station*: (street, metres along its designed axis, side,
//! offset from the axis). The point and the facing both come from the axis' frame there
//! (`geom::chain_at`), so a roadside thing always stands square to its road:
//!
//! * **heading** of a roadside prop = from it towards its road, perpendicular to the axis.
//!   The app turns the model so that its *front* points along `heading`: a lamp's arm reaches
//!   out over the road, a bench's seat faces the road, a bin's opening faces the road.
//!   (A model whose arm is on its local −y is put with rotation `heading + 180°`.)
//! * A lamp in the middle of a median (`hint == "median"`, a twin-arm lamp) has its heading
//!   towards the right-hand carriageway (perpendicular to the axis).
//! * Trees have a hashed heading (just a rotation for variety) and `scale` 0.8–1.2.
//!
//! Rhythm: lamps and trees are not jittered. Along each street the usable stretch (between
//! the clearances at its two ends) is divided into equal steps as close as possible to the
//! class's spacing, so every street has a regular rhythm that starts and ends the same way at
//! each junction. Two-sided streets have their lamps staggered (the second side half a step
//! out of phase). Trees on a side with lamps are put between the lamps at equal steps.
//! A station blocked by a zebra, a path's mouth or a junction is nudged along by up to a
//! quarter of a step, or dropped.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::design::{DStreet, Design};
use crate::geom::{self, Bbox, Frame, Grid, V2};
use crate::input::Input;
use crate::junction::EndAt;
use crate::section::Median;
use crate::topo::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PropKind {
    Lamp,
    Tree,
    Bench,
    Bin,
    Bollard,
    Hydrant,
    PostBox,
    BikeStand,
}

/// Something to put on the map.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Prop {
    pub kind: PropKind,
    pub at: V2,
    /// The heading the object faces. For a lamp and any roadside thing: the heading from it
    /// towards its road (perpendicular to the road there) — the app turns its model so that
    /// its front (a lamp's arm) points that way.
    pub heading: f64,
    /// The street it belongs to (index into the design's `net.streets`, as `DStreet::street`)
    /// and how far along its laid axis (m), when it is a roadside thing.
    pub street: Option<(usize, f64)>,
    /// OSM has it here (else the designer put it).
    pub mapped: bool,
    /// For trees: a size factor (0.8..1.2) and a kind hint ("broadleaf", "conifer").
    /// Lamps: "side" (by the kerb), "median" (twin-arm lamp in a median's middle), "corner"
    /// (OSM's lamp at a junction's corner). Others: what OSM calls it ("bench",
    /// "picnic_table", "waste_basket"…).
    pub scale: f64,
    pub hint: String,
}

/// Places nothing may stand on, for sowing and checking (everything the design paves, and
/// what the app adds: buildings, water).
#[derive(Clone, Debug, Default)]
pub struct Keepout {
    /// Rings (any orientation).
    pub areas: Vec<Vec<V2>>,
    grid: crate::geom::Grid,
    boxes: Vec<crate::geom::Bbox>,
}

impl Keepout {
    pub fn new() -> Keepout {
        Keepout { areas: Vec::new(), grid: crate::geom::Grid::new(25.0), boxes: Vec::new() }
    }

    pub fn add(&mut self, ring: Vec<V2>) {
        if ring.len() < 3 {
            return;
        }
        let b = crate::geom::Bbox::of(&ring);
        self.grid.insert(self.areas.len(), b);
        self.boxes.push(b);
        self.areas.push(ring);
    }

    /// Is `p` within `margin` of anything kept out (inside one, or closer than `margin` to
    /// its edge)?
    pub fn blocked(&self, p: V2, margin: f64) -> bool {
        let q = crate::geom::Bbox { min: p, max: p }.grow(margin);
        self.grid.query(q).into_iter().any(|i| self.hit(i, p, margin))
    }

    /// The areas (indices into `areas`, ascending) `p` is within `margin` of.
    pub fn hits(&self, p: V2, margin: f64) -> Vec<usize> {
        let q = crate::geom::Bbox { min: p, max: p }.grow(margin);
        self.grid.query(q).into_iter().filter(|&i| self.hit(i, p, margin)).collect()
    }

    fn hit(&self, i: usize, p: V2, margin: f64) -> bool {
        let r = &self.areas[i];
        self.boxes[i].grow(margin).contains(p)
            && (crate::geom::inside(r, p) || (margin > 0.0 && (0..r.len()).any(|k| crate::geom::dist_to_segment(p, r[k], r[(k + 1) % r.len()]) < margin)))
    }

    /// Everything the design paves: each street's band with its sidewalks, each junction's
    /// outline, each path's band. (Tunnels are left out: what stands above them is free.)
    pub fn of_design(design: &Design) -> Keepout {
        let mut k = Keepout::new();
        for st in &design.streets {
            if design.net.streets.get(st.street).is_some_and(|s| s.tunnel) {
                continue;
            }
            let pts = geom::chain_points(&st.segs, 2.0);
            if pts.len() >= 2 {
                k.add(geom::band(&pts, st.section.half_width(0), st.section.half_width(1)));
            }
        }
        for j in &design.layout.junctions {
            k.add(j.outline.clone());
        }
        for p in &design.paths {
            if p.tunnel || p.pts.len() < 2 {
                continue;
            }
            let h = (p.width * 0.5).max(0.5);
            k.add(geom::band(&p.pts, h, h));
        }
        k
    }
}

// ---------------------------------------------------------------------------------------
// The rules' numbers.

/// Behind the kerb: a lamp's post (m).
const LAMP_BEHIND_KERB: f64 = 0.6;
/// … where there is no kerb (rural roads: on the shoulder's edge).
const LAMP_NO_KERB: f64 = 0.8;
/// The least verge a lamp's post stands in the middle of (m).
const LAMP_MIN_VERGE: f64 = 1.0;
/// No made lamp nearer an arm's end than this (m).
const LAMP_ARM_CLEAR: f64 = 6.0;
/// No street tree nearer an arm's end (a junction) than this (m).
const TREE_JUNCTION_CLEAR: f64 = 10.0;
/// Trees and lamps at least this far apart (m).
const TREE_LAMP_CLEAR: f64 = 4.0;
/// Keep made lamps/trees this far (along the street) from a zebra's middle (m).
const LAMP_ZEBRA_CLEAR: f64 = 5.0;
const TREE_ZEBRA_CLEAR: f64 = 7.0;
/// … and from a path's mouth (m).
const LAMP_MOUTH_CLEAR: f64 = 3.0;
const TREE_MOUTH_CLEAR: f64 = 5.0;
/// The least verge a street tree stands in, and the least grass median (m).
const TREE_MIN_VERGE: f64 = 1.5;
const TREE_MIN_MEDIAN: f64 = 3.0;
/// The least grass median that may carry a central row of lamps (m).
const LAMP_MIN_MEDIAN: f64 = 4.0;
/// OSM furniture within this distance of a street's outer edge belongs to it (m).
const NEAR_STREET: f64 = 6.0;
/// … and is put back on the street's sidewalk when within this of its outer edge (m).
const SNAP_BEYOND: f64 = 1.5;

/// Lamp spacing range of a street (m) by its kind, None: no lamps unless OSM says `lit=yes`.
fn lamp_spacing(kind: Kind) -> Option<(f64, f64)> {
    match kind.class() {
        0 => Some((25.0, 30.0)),
        1 if kind == Kind::LivingStreet => Some((22.0, 28.0)),
        1 => Some((28.0, 35.0)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------
// A laid street as the placing sees it.

struct Run<'a> {
    st: &'a DStreet,
    /// Index into `net.streets`.
    street: usize,
    /// The axis sampled every metre (for projecting points on it).
    pts: Vec<V2>,
    len: f64,
    kind: Kind,
    /// Laid on the ground (not a bridge, not in a tunnel, layer 0).
    ground: bool,
    tunnel: bool,
    /// For a street's hashed choices: its name (so one named street keeps one look), else
    /// its first way.
    key: i64,
    lit: Option<bool>,
    divided: bool,
    oneway: bool,
}

impl Run<'_> {
    fn frame(&self, s: f64) -> Frame {
        geom::chain_at(&self.st.segs, s)
    }

    fn kerb(&self, side: usize) -> f64 {
        self.st.section.kerb_offset(side)
    }

    fn half(&self, side: usize) -> f64 {
        self.st.section.half_width(side)
    }

    /// The point `off` metres out from the axis on `side` at `s`, and the heading from it
    /// towards the road (perpendicular to the axis).
    fn place(&self, s: f64, side: usize, off: f64) -> (V2, f64) {
        let f = self.frame(s);
        if side == 0 {
            (f.at - f.right() * off, geom::norm_deg(f.heading + 90.0))
        } else {
            (f.at + f.right() * off, geom::norm_deg(f.heading - 90.0))
        }
    }

    /// Where `p` lies by this street: (metres along, side, distance from the axis); None when
    /// it lies beyond either end (in a junction, past a dead end).
    fn locate(&self, p: V2) -> Option<(f64, usize, f64)> {
        let (s, off) = geom::project(&self.pts, p);
        let f = self.frame(s);
        if (p - f.at).dot(f.dir()).abs() > 0.75 {
            return None;
        }
        Some((s, usize::from(off > 0.0), off.abs()))
    }

    /// The lamps' offset from the axis on a side.
    fn lamp_offset(&self, side: usize) -> f64 {
        let sd = &self.st.section.sides[side];
        // (in the middle of a verge wide enough to take the post, in line with its trees;
        // else on the sidewalk just behind the kerb, or on the shoulder's edge)
        if sd.verge >= LAMP_MIN_VERGE {
            return self.kerb(side) + sd.verge * 0.5;
        }
        self.kerb(side) + if sd.kerb > 0.0 { LAMP_BEHIND_KERB } else { LAMP_NO_KERB }
    }

    /// The clearance (m along the axis) at an end: none of `what` nearer the end than this.
    fn clear(&self, at_end: bool, junction: f64, joined: f64) -> f64 {
        match self.st.ends[at_end as usize] {
            EndAt::Junction { .. } => junction,
            EndAt::Joined { .. } => joined,
            EndAt::DeadEnd => 3.0,
            EndAt::MapEdge => 1.0,
        }
    }
}

fn name_key(name: &str) -> i64 {
    // FNV-1a
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in name.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h as i64
}

fn runs(design: &Design) -> Vec<Run<'_>> {
    let mut out = Vec::new();
    for st in &design.streets {
        let Some(s) = design.net.streets.get(st.street) else { continue };
        let len = geom::chain_length(&st.segs);
        if st.segs.is_empty() || len <= 0.0 {
            continue;
        }
        let key = if !s.name.is_empty() { name_key(&s.name) } else { s.ways.first().copied().unwrap_or(st.street as i64) };
        out.push(Run {
            st,
            street: st.street,
            pts: geom::chain_points(&st.segs, 1.0),
            len,
            kind: s.kind,
            ground: !s.bridge && !s.tunnel && s.layer == 0,
            tunnel: s.tunnel,
            key,
            lit: s.lit,
            divided: s.divided.is_some() || st.section.median_width > 0.0,
            oneway: s.oneway,
        });
    }
    out
}

/// What may not be stood on, split by what it is, with the street each band belongs to.
struct Blocks {
    /// Carriageways (kerb to kerb, a median left free) of streets on the ground.
    roads: Keepout,
    /// Full bands (with sidewalks) of streets on the ground; `band_owner[i]` = run index.
    bands: Keepout,
    band_owner: Vec<usize>,
    outlines: Keepout,
    paths: Keepout,
    /// The bands of streets off the ground (bridges, ramps): nothing tall stands under them.
    raised: Keepout,
}

impl Blocks {
    fn new(design: &Design, runs: &[Run]) -> Blocks {
        let mut b = Blocks { roads: Keepout::new(), bands: Keepout::new(), band_owner: Vec::new(), outlines: Keepout::new(), paths: Keepout::new(), raised: Keepout::new() };
        for (ri, r) in runs.iter().enumerate() {
            if r.tunnel {
                continue;
            }
            let pts = geom::chain_points(&r.st.segs, 2.0);
            if pts.len() < 2 {
                continue;
            }
            if !r.ground {
                // (only where the design lifts it off the ground: a deck nothing tall stands
                // under; a street tagged up a layer but laid on the ground blocks nothing)
                let lift = design.streets.iter().position(|s| std::ptr::eq(s, r.st)).and_then(|i| design.lifts.get(i));
                if let Some(lift) = lift.filter(|l| !l.is_empty()) {
                    let mut run: Vec<V2> = Vec::new();
                    let mut flush = |run: &mut Vec<V2>| {
                        if run.len() >= 2 {
                            b.raised.add(geom::band(run, r.half(0), r.half(1)));
                        }
                        run.clear();
                    };
                    let n = (r.len / 2.0).ceil().max(1.0) as usize;
                    for k in 0..=n {
                        let s = r.len * k as f64 / n as f64;
                        if crate::design::lift_at(lift, s) >= 2.0 {
                            run.push(r.frame(s).at);
                        } else {
                            flush(&mut run);
                        }
                    }
                    flush(&mut run);
                }
                continue;
            }
            let sec = &r.st.section;
            let m = sec.median_width * 0.5;
            if m > 0.0 {
                // each carriageway on its own (the median between them is free ground)
                b.roads.add(geom::band(&pts, r.kerb(0), -m));
                b.roads.add(geom::band(&pts, -m, r.kerb(1)));
            } else {
                b.roads.add(geom::band(&pts, r.kerb(0), r.kerb(1)));
            }
            b.bands.add(geom::band(&pts, r.half(0), r.half(1)));
            b.band_owner.push(ri);
        }
        for j in &design.layout.junctions {
            b.outlines.add(j.outline.clone());
        }
        for p in &design.paths {
            if p.tunnel || p.bridge || p.layer != 0 || p.pts.len() < 2 {
                continue;
            }
            let h = (p.width * 0.5).max(0.5);
            b.paths.add(geom::band(&p.pts, h, h));
        }
        b
    }

    /// May a lamp or a piece of furniture stand at `p`? (not on a carriageway, a path, or a
    /// junction's paved area)
    fn lamp_ok(&self, p: V2, outline_margin: f64) -> bool {
        !self.roads.blocked(p, 0.3) && !self.paths.blocked(p, 0.3) && !self.outlines.blocked(p, outline_margin) && !self.raised.blocked(p, 1.0)
    }

    /// May a tree of run `own` stand at `p`? (clear of carriageways, paths, junctions, and of
    /// every other street's band: its sidewalks)
    fn tree_ok(&self, p: V2, own: Option<usize>) -> bool {
        if self.roads.blocked(p, 0.6) || self.paths.blocked(p, 1.0) || self.outlines.blocked(p, 2.0) || self.raised.blocked(p, 3.0) {
            return false;
        }
        !self.bands.hits(p, 0.3).into_iter().any(|i| Some(self.band_owner[i]) != own)
    }
}

/// Spatial index of runs for "which street is this point by".
struct Near {
    grid: Grid,
    boxes: Vec<Bbox>,
}

impl Near {
    fn new(runs: &[Run]) -> Near {
        let mut grid = Grid::new(40.0);
        let mut boxes = Vec::new();
        for (i, r) in runs.iter().enumerate() {
            let b = Bbox::of(&r.pts).grow(r.half(0).max(r.half(1)) + NEAR_STREET + 1.0);
            grid.insert(i, b);
            boxes.push(b);
        }
        Near { grid, boxes }
    }

    /// The street `p` stands by (within its band + `reach`): (run, s, side, distance from the
    /// axis). The one whose kerb is nearest (a point on a roadway belongs to that roadway).
    fn by(&self, runs: &[Run], p: V2, reach: f64, ground: bool) -> Option<(usize, f64, usize, f64)> {
        let mut best: Option<(f64, (usize, f64, usize, f64))> = None;
        for i in self.grid.query(Bbox { min: p, max: p }) {
            let r = &runs[i];
            if !self.boxes[i].contains(p) || r.tunnel || (ground && !r.ground) {
                continue;
            }
            let Some((s, side, d)) = r.locate(p) else { continue };
            if d > r.half(side) + reach {
                continue;
            }
            let score = d - r.kerb(side);
            if best.map_or(true, |b| score < b.0) {
                best = Some((score, (i, s, side, d)));
            }
        }
        best.map(|b| b.1)
    }
}

/// Equal steps between `lo` and `hi` as near `step` as may be: the stations (both ends
/// included); one in the middle of a stretch shorter than half a step.
fn rhythm(lo: f64, hi: f64, step: f64) -> (Vec<f64>, f64) {
    if hi < lo || step <= 0.0 {
        return (Vec::new(), step);
    }
    let span = hi - lo;
    if span < step * 0.5 {
        return (vec![(lo + hi) * 0.5], step);
    }
    let n = (span / step).round().max(1.0) as usize;
    let d = span / n as f64;
    ((0..=n).map(|k| lo + d * k as f64).collect(), d)
}

/// A station nudged off what blocks it (stretches along the street): the nearest free one
/// within `room`, in 0.5 m steps.
fn nudge(s: f64, room: f64, lo: f64, hi: f64, blocked: &dyn Fn(f64) -> bool) -> Option<f64> {
    if !blocked(s) {
        return Some(s);
    }
    let mut k = 1;
    while k as f64 * 0.5 <= room {
        for c in [s + k as f64 * 0.5, s - k as f64 * 0.5] {
            if c >= lo && c <= hi && !blocked(c) {
                return Some(c);
            }
        }
        k += 1;
    }
    None
}

/// Stretches of a street kept clear on one side: (from, to) along it; side None: both.
#[derive(Default)]
struct Clear {
    lamp: Vec<(f64, f64, Option<usize>)>,
    tree: Vec<(f64, f64, Option<usize>)>,
}

impl Clear {
    fn lamp_blocked(&self, s: f64, side: Option<usize>) -> bool {
        self.lamp.iter().any(|&(a, b, sd)| s >= a && s <= b && (sd.is_none() || side.is_none() || sd == side))
    }
    fn tree_blocked(&self, s: f64, side: Option<usize>) -> bool {
        self.tree.iter().any(|&(a, b, sd)| s >= a && s <= b && (sd.is_none() || side.is_none() || sd == side))
    }
}

/// OSM's furniture kinds.
fn furniture_kind(p: &crate::input::Point) -> Option<(PropKind, &'static str)> {
    Some(match (p.tag("amenity"), p.tag("emergency"), p.tag("barrier"), p.tag("leisure")) {
        ("bench", ..) => (PropKind::Bench, "bench"),
        (.., "picnic_table") => (PropKind::Bench, "picnic_table"),
        ("waste_basket", ..) => (PropKind::Bin, "waste_basket"),
        ("post_box", ..) => (PropKind::PostBox, "post_box"),
        ("bicycle_parking", ..) => (PropKind::BikeStand, "bicycle_parking"),
        (_, "fire_hydrant", ..) => (PropKind::Hydrant, "fire_hydrant"),
        (_, _, "bollard", _) => (PropKind::Bollard, "bollard"),
        _ => return None,
    })
}

/// Where on a side of a street a piece of furniture of a kind stands (offset from the axis).
fn furniture_offset(r: &Run, side: usize, kind: PropKind) -> f64 {
    let sd = &r.st.section.sides[side];
    let k = r.kerb(side);
    let out = sd.outside();
    match kind {
        PropKind::Lamp => r.lamp_offset(side),
        // seats and stands at the back of the sidewalk (out of the walkers' way), facing the road
        PropKind::Bench | PropKind::BikeStand if sd.sidewalk >= 1.8 => k + out - 0.7,
        PropKind::Bench | PropKind::BikeStand if out > 0.0 => k + out + 0.7,
        PropKind::Bench | PropKind::BikeStand => k + 1.5,
        // hydrants in the middle of a verge, else by the kerb
        PropKind::Hydrant if sd.verge >= 1.0 => k + sd.verge * 0.5,
        PropKind::Bollard => k + 0.35,
        // bins, post boxes, hydrants: by the kerb on the sidewalk (or the verge)
        _ if out > 0.0 => k + 0.5,
        _ => k + 0.8,
    }
}

/// The point where the ray from `from` through `p` last leaves `ring`, and its direction.
fn ray_exit(ring: &[V2], from: V2, p: V2) -> Option<(V2, V2)> {
    let d = (p - from).normalize_or_zero();
    if d == V2::ZERO {
        return None;
    }
    let far = from + d * 1000.0;
    let mut best: Option<f64> = None;
    for k in 0..ring.len() {
        if let Some((t, _)) = geom::seg_cross(from, far, ring[k], ring[(k + 1) % ring.len()]) {
            if best.map_or(true, |b| t > b) {
                best = Some(t);
            }
        }
    }
    best.map(|t| (from + (far - from) * t, d))
}

struct Placed {
    props: Vec<Prop>,
    /// The lamps' points (made and OSM), for the distances between things.
    lamps: Vec<V2>,
    trees: Vec<V2>,
}

/// Lamps, street trees and OSM's street furniture: see `docs/roadnet.md`, stage G.
pub fn street_props(design: &Design, input: &Input) -> Vec<Prop> {
    let runs = runs(design);
    let blocks = Blocks::new(design, &runs);
    let near = Near::new(&runs);
    let seed = input.seed;
    let clip_ok = |p: V2| input.clip.min.x > input.clip.max.x || input.clip.contains(p);
    let mut out = Placed { props: Vec::new(), lamps: Vec::new(), trees: Vec::new() };

    // --- what keeps a street's stretch clear: zebras and path mouths
    let mut clear: Vec<Clear> = runs.iter().map(|_| Clear::default()).collect();
    let by_street: BTreeMap<usize, usize> = runs.iter().enumerate().map(|(i, r)| (r.street, i)).collect();
    for z in &design.zebras {
        if let Some(&ri) = by_street.get(&z.street) {
            clear[ri].lamp.push((z.along - LAMP_ZEBRA_CLEAR, z.along + LAMP_ZEBRA_CLEAR, None));
            clear[ri].tree.push((z.along - TREE_ZEBRA_CLEAR, z.along + TREE_ZEBRA_CLEAR, None));
        }
    }
    for p in &design.paths {
        if p.pts.len() < 2 {
            continue;
        }
        for e in [p.pts[0], p.pts[p.pts.len() - 1]] {
            // a path ends at a street's sidewalk: its mouth there
            for (ri, r) in runs.iter().enumerate() {
                if !Bbox::of(&r.pts).grow(r.half(0).max(r.half(1)) + 3.0).contains(e) {
                    continue;
                }
                let Some((s, side, d)) = r.locate(e) else { continue };
                if d <= r.half(side) + 2.0 && d >= r.kerb(side) - 0.5 {
                    let w = p.width * 0.5;
                    clear[ri].lamp.push((s - w - LAMP_MOUTH_CLEAR, s + w + LAMP_MOUTH_CLEAR, Some(side)));
                    clear[ri].tree.push((s - w - TREE_MOUTH_CLEAR, s + w + TREE_MOUTH_CLEAR, Some(side)));
                }
            }
        }
    }

    // --- OSM's lamps: snapped to their street's kerb, facing it
    // (run, side) → the stations OSM has lamps at
    let mut osm_lamps: BTreeMap<(usize, usize), Vec<f64>> = BTreeMap::new();
    for p in input.points.iter().filter(|p| p.tag("highway") == "street_lamp") {
        if !clip_ok(p.at) {
            continue;
        }
        if let Some(prop) = place_osm(design, &runs, &near, &blocks, p, PropKind::Lamp, "side", seed, &mut osm_lamps) {
            out.lamps.push(prop.at);
            out.props.push(prop);
        }
    }

    // --- made lamps
    for (ri, r) in runs.iter().enumerate() {
        if r.tunnel || r.lit == Some(false) {
            continue;
        }
        let range = match (lamp_spacing(r.kind), r.lit) {
            (Some(sp), _) => sp,
            (None, Some(true)) => (30.0, 35.0),
            _ => continue,
        };
        // (one-lane slip roads and ramps: lit by the main road's lamps)
        if r.st.section.lanes_fwd + r.st.section.lanes_back <= 1 && r.kind.class() == 0 {
            continue;
        }
        let step = range.0 + (range.1 - range.0) * geom::hash01(r.key, 11, seed);
        let lo = r.clear(false, LAMP_ARM_CLEAR, step * 0.5);
        let hi = r.len - r.clear(true, LAMP_ARM_CLEAR, step * 0.5);
        let sec = &r.st.section;
        let wide = r.divided || sec.roadway_width() >= 12.0;
        let median_row = sec.median == Median::Grass && sec.median_width >= LAMP_MIN_MEDIAN && r.ground && geom::hash01(r.key, 12, seed) < 0.4;
        let osm_on = |side: usize| osm_lamps.get(&(ri, side)).cloned().unwrap_or_default();
        // which sides, and each side's phase (0 or half a step)
        let mut sides: Vec<(Option<usize>, bool)> = Vec::new();
        if median_row {
            sides.push((None, false));
        } else if wide {
            sides.push((Some(1), false));
            sides.push((Some(0), true));
        } else {
            let (n0, n1) = (osm_on(0).len(), osm_on(1).len());
            let (w0, w1) = (sec.sides[0].outside(), sec.sides[1].outside());
            let side = if n0 != n1 {
                usize::from(n1 > n0)
            } else if (w0 > 0.0) != (w1 > 0.0) {
                usize::from(w1 > 0.0)
            } else if r.oneway {
                1
            } else {
                usize::from(geom::hash01(r.key, 13, seed) < 0.5)
            };
            sides.push((Some(side), false));
        }
        let (stations, d) = rhythm(lo, hi, step);
        for (side, half) in sides {
            // OSM's lamps on this side (any side, for a one-sided street) replace the made ones
            let theirs: Vec<f64> = match side {
                Some(sd) if wide => osm_on(sd),
                _ => [osm_on(0), osm_on(1)].concat(),
            };
            if theirs.len() >= 2 {
                continue;
            }
            let list: Vec<f64> = if half { stations.windows(2).map(|w| (w[0] + w[1]) * 0.5).collect() } else { stations.clone() };
            for s0 in list {
                let blocked = |s: f64| clear[ri].lamp_blocked(s, side) || theirs.iter().any(|t| (t - s).abs() < step * 0.8);
                let Some(s) = nudge(s0, d * 0.25, lo, hi, &blocked) else { continue };
                let (at, heading, hint) = match side {
                    Some(sd) => {
                        let (at, h) = r.place(s, sd, r.lamp_offset(sd));
                        (at, h, "side")
                    }
                    None => {
                        let f = r.frame(s);
                        (f.at, geom::norm_deg(f.heading + 90.0), "median")
                    }
                };
                if !clip_ok(at) || (r.ground && !blocks.lamp_ok(at, 1.0)) || (!r.ground && blocks.outlines.blocked(at, 1.0)) {
                    continue;
                }
                if out.lamps.iter().any(|q| q.distance(at) < 8.0) {
                    continue;
                }
                out.lamps.push(at);
                out.props.push(Prop { kind: PropKind::Lamp, at, heading, street: Some((r.street, s)), mapped: false, scale: 1.0, hint: hint.into() });
            }
        }
    }

    // --- OSM's furniture and trees
    let mut osm_trees: BTreeMap<(usize, usize), Vec<f64>> = BTreeMap::new();
    for p in &input.points {
        if !clip_ok(p.at) {
            continue;
        }
        if p.tag("natural") == "tree" {
            if let Some(prop) = place_osm_tree(&runs, &near, &blocks, p.at, p.id, leaf_hint(p.tag("leaf_type")), seed, &mut osm_trees, &out) {
                out.trees.push(prop.at);
                out.props.push(prop);
            }
            continue;
        }
        let Some((kind, hint)) = furniture_kind(p) else { continue };
        let mut dummy = BTreeMap::new();
        if let Some(prop) = place_osm(design, &runs, &near, &blocks, p, kind, hint, seed, &mut dummy) {
            out.props.push(prop);
        }
    }
    for w in input.ways.iter().filter(|w| w.tag("natural") == "tree_row" && w.pts.len() >= 2) {
        let l = geom::length(&w.pts);
        let n = (l / 9.0).round().max(1.0) as usize;
        for k in 0..=n {
            let at = geom::point_at(&w.pts, l * k as f64 / n as f64).0;
            if !clip_ok(at) || out.trees.iter().any(|q| q.distance(at) < 3.0) {
                continue;
            }
            if let Some(prop) = place_osm_tree(&runs, &near, &blocks, at, w.id.wrapping_mul(1000).wrapping_add(k as i64), leaf_hint(w.tag("leaf_type")), seed, &mut osm_trees, &out) {
                out.trees.push(prop.at);
                out.props.push(prop);
            }
        }
    }

    // --- street trees: in verges and on wide grass medians
    for (ri, r) in runs.iter().enumerate() {
        if !r.ground || r.kind == Kind::Motorway {
            continue;
        }
        let sec = &r.st.section;
        let step = 8.0 + 4.0 * geom::hash01(r.key, 21, seed);
        let lo = r.clear(false, TREE_JUNCTION_CLEAR, step * 0.5);
        let hi = r.len - r.clear(true, TREE_JUNCTION_CLEAR, step * 0.5);
        if hi < lo {
            continue;
        }
        let base = 0.9 + 0.2 * geom::hash01(r.key, 22, seed);
        let hint = if r.kind.class() <= 1 && geom::hash01(r.key, 23, seed) < 0.08 { "conifer" } else { "broadleaf" };
        // (how much the street turns along its length, in degrees)
        let turning: f64 = r.pts.windows(3).map(|w| geom::norm_deg(geom::heading_of(w[2] - w[1]) - geom::heading_of(w[1] - w[0]) + 180.0) - 180.0).map(f64::abs).sum();
        let straight = turning < 25.0;
        let mut rows: Vec<(Option<usize>, f64)> = Vec::new();
        for side in 0..2 {
            // (a tree strip is between the kerb and a sidewalk, or along a street proper, or a
            // straight lane (an avenue to a gate): the grass edge of a yard's winding lane gets
            // no row of trees a metre off it, which would read as trees strewn by the asphalt)
            if sec.sides[side].verge >= TREE_MIN_VERGE && (sec.sides[side].sidewalk > 0.0 || r.kind.class() <= 1 || straight) {
                rows.push((Some(side), r.kerb(side) + sec.sides[side].verge * 0.5));
            }
        }
        if sec.median == Median::Grass && sec.median_width >= TREE_MIN_MEDIAN {
            rows.push((None, 0.0));
        }
        for (side, off) in rows {
            // OSM's own trees on this row replace the made ones
            let theirs: Vec<f64> = match side {
                Some(sd) => osm_trees.get(&(ri, sd)).cloned().unwrap_or_default(),
                None => Vec::new(),
            };
            if theirs.len() >= 3 {
                continue;
            }
            // the anchors: the stretch's ends and the lamps of this row (trees go between them)
            let mut lamps_here: Vec<f64> = out
                .props
                .iter()
                .filter(|p| p.kind == PropKind::Lamp && p.street.is_some_and(|(st, _)| st == r.street))
                .filter_map(|p| {
                    let (s, sd, _) = r.locate(p.at)?;
                    let same = match side {
                        Some(x) => sd == x && p.hint != "median",
                        None => p.hint == "median",
                    };
                    (same && s > lo && s < hi).then_some(s)
                })
                .collect();
            lamps_here.sort_by(f64::total_cmp);
            let mut stations: Vec<f64> = Vec::new();
            let mut a = (lo, false);
            for b in lamps_here.iter().map(|&s| (s, true)).chain(std::iter::once((hi, false))) {
                let st = rhythm(a.0, b.0, step).0;
                let n = st.len();
                for (k, s) in st.into_iter().enumerate() {
                    // (not on a lamp: the stations at a lamp's anchor are left out)
                    if n > 1 && ((k == 0 && a.1) || (k + 1 == n && b.1)) {
                        continue;
                    }
                    stations.push(s);
                }
                a = b;
            }
            for (k, s0) in stations.into_iter().enumerate() {
                let blocked = |s: f64| clear[ri].tree_blocked(s, side) || theirs.iter().any(|t| (t - s).abs() < step * 0.7);
                let Some(s) = nudge(s0, step * 0.25, lo, hi, &blocked) else { continue };
                let at = match side {
                    Some(sd) => r.place(s, sd, off).0,
                    None => r.frame(s).at,
                };
                if !clip_ok(at) || !blocks.tree_ok(at, Some(ri)) {
                    continue;
                }
                if out.lamps.iter().any(|q| q.distance(at) < TREE_LAMP_CLEAR) || out.trees.iter().any(|q| q.distance(at) < 3.0) {
                    continue;
                }
                let id = (r.street as i64) * 4 + side.map_or(2, |x| x as i64);
                let scale = (base * (0.9 + 0.2 * geom::hash01(id, k as i64, seed ^ 0x51))).clamp(0.8, 1.2);
                let heading = geom::hash01(id, k as i64, seed ^ 0x52) * 360.0;
                out.trees.push(at);
                out.props.push(Prop { kind: PropKind::Tree, at, heading, street: Some((r.street, s)), mapped: false, scale, hint: hint.into() });
            }
        }
    }
    out.props
}

fn leaf_hint(leaf: &str) -> &'static str {
    if leaf == "needleleaved" { "conifer" } else { "broadleaf" }
}

/// One of OSM's lamps or pieces of furniture placed: snapped by its street, put out of a
/// junction's paved area at its corner, faced to a path, or left where it is.
#[allow(clippy::too_many_arguments)]
fn place_osm(design: &Design, runs: &[Run], near: &Near, blocks: &Blocks, p: &crate::input::Point, kind: PropKind, hint: &str, seed: u64, stations: &mut BTreeMap<(usize, usize), Vec<f64>>) -> Option<Prop> {
    let mk = |at: V2, heading: f64, street: Option<(usize, f64)>, hint: &str| Prop { kind, at, heading: geom::norm_deg(heading), street, mapped: true, scale: 1.0, hint: hint.to_string() };
    // by a street: snapped to its kind's offset (when on the street's band or just off it),
    // else left where it is, facing the street
    if let Some((ri, s, side, d)) = near.by(runs, p.at, NEAR_STREET, true) {
        let r = &runs[ri];
        if d <= r.half(side) + SNAP_BEYOND || kind == PropKind::Lamp {
            let (at, h) = r.place(s, side, furniture_offset(r, side, kind));
            if blocks.lamp_ok(at, 0.3) {
                if kind == PropKind::Lamp {
                    stations.entry((ri, side)).or_default().push(s);
                }
                return Some(mk(at, h, Some((r.street, s)), hint));
            }
        } else if blocks.lamp_ok(p.at, 0.3) {
            let h = r.place(s, side, d).1;
            return Some(mk(p.at, h, Some((r.street, s)), hint));
        }
    }
    // in a junction's paved area: put just out of it at its corner, facing the centre
    for j in &design.layout.junctions {
        if j.outline.len() >= 3 && Bbox::of(&j.outline).grow(1.0).contains(p.at) && geom::inside(&j.outline, p.at) {
            let (edge, d) = ray_exit(&j.outline, j.centre, p.at)?;
            let at = edge + d * 0.6;
            if !blocks.lamp_ok(at, 0.3) {
                return None;
            }
            let hint = if kind == PropKind::Lamp { "corner" } else { hint };
            return Some(mk(at, geom::heading_of(j.centre - at), None, hint));
        }
    }
    // on a roadway (of a street not on the ground…) or a path: dropped unless it can be put
    // beside the path
    for dp in &design.paths {
        if dp.pts.len() < 2 || dp.bridge || dp.tunnel || dp.layer != 0 {
            continue;
        }
        let h = (dp.width * 0.5).max(0.5);
        let (s, off) = geom::project(&dp.pts, p.at);
        if off.abs() > h + 3.0 {
            continue;
        }
        let (q, dir) = geom::point_at(&dp.pts, s);
        let n = V2::new(dir.y, -dir.x) * if off >= 0.0 { 1.0 } else { -1.0 };
        let at = if off.abs() < h + 0.5 { q + n * (h + 0.5) } else { p.at };
        if !blocks.lamp_ok(at, 0.3) {
            return None;
        }
        return Some(mk(at, geom::heading_of(-n), None, hint));
    }
    // (a lamp by no street or path, in a field or a car park, would stand alone: left out)
    if kind == PropKind::Lamp || !blocks.lamp_ok(p.at, 0.0) {
        return None;
    }
    let heading = p.tag("direction").parse::<f64>().ok().unwrap_or_else(|| geom::hash01(p.id, 31, seed) * 360.0);
    Some(mk(p.at, heading, None, hint))
}

/// One of OSM's trees: kept where it is when that is free ground; on a street's sidewalk or
/// roadway it is moved into that side's verge (or behind the sidewalk); else dropped.
#[allow(clippy::too_many_arguments)]
fn place_osm_tree(runs: &[Run], near: &Near, blocks: &Blocks, at: V2, id: i64, hint: &str, seed: u64, stations: &mut BTreeMap<(usize, usize), Vec<f64>>, out: &Placed) -> Option<Prop> {
    let scale = 0.8 + 0.4 * geom::hash01(id, 41, seed);
    let heading = geom::hash01(id, 42, seed) * 360.0;
    let mk = |at: V2, street: Option<(usize, f64)>| Prop { kind: PropKind::Tree, at, heading, street, mapped: true, scale, hint: hint.to_string() };
    let clear_of_lamps = |q: V2| !out.lamps.iter().any(|l| l.distance(q) < TREE_LAMP_CLEAR * 0.5);
    let by = near.by(runs, at, 2.0, true);
    if let Some((ri, s, side, d)) = by {
        let r = &runs[ri];
        let sd = &r.st.section.sides[side];
        if d <= r.half(side) {
            // on the street: into its verge, else behind its sidewalk
            let off = if sd.verge >= 1.0 { r.kerb(side) + sd.verge * 0.5 } else { r.half(side) + 1.0 };
            let q = r.place(s, side, off).0;
            if !blocks.tree_ok(q, Some(ri)) || !clear_of_lamps(q) {
                return None;
            }
            if sd.verge >= 1.0 {
                stations.entry((ri, side)).or_default().push(s);
            }
            return Some(mk(q, Some((r.street, s))));
        }
    }
    if !blocks.tree_ok(at, None) || !clear_of_lamps(at) {
        return None;
    }
    Some(mk(at, None))
}

// ---------------------------------------------------------------------------------------
// Sowing.

/// A small deterministic random stream (xorshift64*).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng((seed ^ 0x2545_F491_4F6C_DD1D).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The most points `sow` makes in one call.
const SOW_MAX: usize = 400_000;

/// Trees sown over `area` (a ring) at `per_hectare`, none closer than `spacing` to another,
/// none within `margin` of anything kept out. Deterministic for a seed.
///
/// A Poisson-disk pattern (Bridson) over the ring: its radius is `spacing`, or larger where
/// the density asked is lower than a pattern of that radius gives (so a sparse wood is still
/// spread evenly, not clumped); the pattern is then thinned to the density (by a hash of each
/// point, so the thinning is even too), and what is blocked is dropped last (so the density
/// is the same everywhere that is free).
pub fn sow(area: &[V2], per_hectare: f64, spacing: f64, margin: f64, keep: &Keepout, seed: u64) -> Vec<V2> {
    if area.len() < 3 || !(per_hectare > 0.0) || !per_hectare.is_finite() || area.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
        return Vec::new();
    }
    let ring_area = geom::area2(area).abs() * 0.5;
    if ring_area < 1.0 {
        return Vec::new();
    }
    let density = per_hectare / 10_000.0; // per m²
    // a maximal Poisson-disk pattern of radius r has about 0.68 / r² points per m²
    let r = spacing.max(0.3).max((0.68 / density).sqrt() * 0.85);
    let bb = Bbox::of(area);
    let size = bb.max - bb.min;
    let cell = r / std::f64::consts::SQRT_2;
    let (nx, ny) = ((size.x / cell).ceil() as usize + 1, (size.y / cell).ceil() as usize + 1);
    if nx.saturating_mul(ny) > SOW_MAX * 4 {
        return Vec::new();
    }
    let mut grid: Vec<u32> = vec![u32::MAX; nx * ny];
    let mut pts: Vec<V2> = Vec::new();
    let mut rng = Rng::new(seed);
    let key = |p: V2| (((p.x - bb.min.x) / cell) as usize, ((p.y - bb.min.y) / cell) as usize);
    let in_area = |p: V2| geom::inside(area, p);
    let free = |grid: &Vec<u32>, pts: &Vec<V2>, p: V2| {
        let (cx, cy) = key(p);
        for y in cy.saturating_sub(2)..=(cy + 2).min(ny - 1) {
            for x in cx.saturating_sub(2)..=(cx + 2).min(nx - 1) {
                let i = grid[y * nx + x];
                if i != u32::MAX && pts[i as usize].distance_squared(p) < r * r {
                    return false;
                }
            }
        }
        true
    };
    // the area's edge grown by r: candidates outside it are not kept
    let near_area = |p: V2| in_area(p);
    let mut active: Vec<usize> = Vec::new();
    // seeds: wherever a stretch of the ring is not covered yet (a ring of narrow parts)
    let step = r.max(cell);
    let (sx, sy) = ((size.x / step).ceil() as usize + 1, (size.y / step).ceil() as usize + 1);
    'seeds: for gy in 0..sy {
        for gx in 0..sx {
            let c = V2::new(bb.min.x + (gx as f64 + rng.next()) * step, bb.min.y + (gy as f64 + rng.next()) * step);
            if c.x > bb.max.x || c.y > bb.max.y || !near_area(c) || !free(&grid, &pts, c) {
                continue;
            }
            let (kx, ky) = key(c);
            grid[ky * nx + kx] = pts.len() as u32;
            active.push(pts.len());
            pts.push(c);
            // grow it (Bridson)
            while let Some(&a) = active.last() {
                let base = pts[a];
                let mut found = false;
                for _ in 0..24 {
                    let ang = rng.next() * std::f64::consts::TAU;
                    let rad = r * (1.0 + rng.next());
                    let q = base + V2::new(ang.cos(), ang.sin()) * rad;
                    if q.x < bb.min.x || q.y < bb.min.y || q.x > bb.max.x || q.y > bb.max.y || !near_area(q) || !free(&grid, &pts, q) {
                        continue;
                    }
                    let (kx, ky) = key(q);
                    grid[ky * nx + kx] = pts.len() as u32;
                    active.push(pts.len());
                    pts.push(q);
                    found = true;
                    break;
                }
                if !found {
                    active.pop();
                }
                if pts.len() >= SOW_MAX {
                    break 'seeds;
                }
            }
        }
    }
    // thinned to the density: the points with the lowest hashes kept
    let want = (ring_area * density).round() as usize;
    if pts.len() > want {
        let mut ranked: Vec<(f64, usize)> = pts.iter().enumerate().map(|(i, _)| (geom::hash01(i as i64, 61, seed), i)).collect();
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut keep_i: Vec<usize> = ranked.into_iter().take(want).map(|(_, i)| i).collect();
        keep_i.sort_unstable();
        pts = keep_i.into_iter().map(|i| pts[i]).collect();
    }
    pts.retain(|p| !keep.blocked(*p, margin));
    pts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rhythm_is_even_and_fits_the_stretch() {
        let (s, d) = rhythm(6.0, 106.0, 30.0);
        assert_eq!(s.len(), 4);
        assert!((d - 33.333).abs() < 0.01);
        assert!((s[0] - 6.0).abs() < 1e-9 && (s[3] - 106.0).abs() < 1e-9);
        assert_eq!(rhythm(6.0, 10.0, 30.0).0, vec![8.0]);
        assert!(rhythm(6.0, 4.0, 30.0).0.is_empty());
    }
}
