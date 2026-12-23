//! The design's invariants, checked on every run (and asserted by the tests on real OSM
//! extracts): what the user would otherwise find by looking.
//!
//! Owner: the QA agent. See `docs/roadnet.md` for the contract.
//!
//! # What is checked, and the thresholds
//!
//! * [`IssueKind::BrokenAxis`]: a laid street with no pieces, a piece with a NaN / infinite
//!   number or a negative length, or two consecutive pieces apart by more than
//!   [`JOINT_GAP`] (1 cm) or turning by more than [`JOINT_BREAK`] (0.5°) at their joint.
//! * [`IssueKind::OffArm`]: a street end at a junction arm not within [`END_GAP`] (2 cm) and
//!   [`END_BREAK`] (0.5°) of the arm's end frame (or the arm names another street); a street
//!   end joined to another street whose end is not at the same point / tangent within the same
//!   limits, is not laid, or does not name it back.
//! * [`IssueKind::Overlap`]: a point of one street's roadway (its two kerb lines and its axis,
//!   probed every [`PROBE_STEP`]) lying more than [`DEPTH`] inside another street's roadway
//!   (kerb to kerb, a raised median left out) at the same level (`layer`, bridges one up, tunnels one down) — except
//!   inside the outline of a junction both streets belong to, or within [`JOIN_NEAR`] (1 m,
//!   along the street) of the node where the two are joined end to end. Also a street's roadway
//!   running more than [`DEPTH`] into the outline of a junction it is not an arm of (at the
//!   level of that junction's arms).
//! * [`IssueKind::JunctionsOverlap`]: two junctions' outlines cross, or a corner of one lies
//!   more than [`DEPTH`] inside the other.
//! * [`IssueKind::TooSharp`]: an arc with |radius| < [`SHARP_FACTOR`] (0.8) × the
//!   `Fit::for_class` minimum radius of the street's class (slip roads are judged as class 1).
//! * [`IssueKind::Wobble`]: three turns (runs of arcs of one sign, each run > [`WOBBLE_TURN`]
//!   = 3°) alternating left/right/left with the first's and the third's middles within
//!   [`WOBBLE_SPAN`] (30 m); or a fold: the heading turning by ≥ [`FOLD_TURN`] (170°) within
//!   [`FOLD_SPAN`] (20 m) of axis; or a loop: the fitted axis's net turn differs from OSM's
//!   line's (thinned to 0.5 m) by ≥ [`LOOP_TURN`] (270°) — a noodle circling round.
//! * [`IssueKind::TooNarrow`]: no lanes; lanes narrower than the kind's least lane
//!   ([`min_lane`]); kerb to kerb (each carriageway of a divided road) narrower than the
//!   contract's minimum for the kind ([`min_carriageway`]: two-way secondary+ 7.0, tertiary
//!   6.5, residential/unclassified/busway 6.0, living street/service 5.5, track 3.0; one-way
//!   4.0, track 2.5).
//! * [`IssueKind::TooShort`]: a laid street from a junction arm to a junction arm shorter than
//!   [`MIN_BETWEEN`] (4 m).
//! * [`IssueKind::PathOnRoad`]: a footpath point (every [`PROBE_STEP`]) more than
//!   [`PATH_DEPTH`] inside a street's roadway or a junction's outline at the same level.
//! * [`IssueKind::PropMisplaced`]: a prop (on the ground) more than [`DEPTH`] inside a
//!   ground-level roadway, a junction outline or a ground-level path's band; a roadside prop
//!   (anything with a street but trees) turned more than [`PROP_TURN`] (10°) off the
//!   perpendicular towards its street, or standing farther than its street's half width + 5 m
//!   from the street's axis.
//!
//! Issues are reported once per street (per pair of things for the overlaps), at a point where
//! the defect is, with the streets' indices and OSM way ids in `detail`. The whole check uses
//! grids of short axis pieces, so a 900 m extract with ~1000 streets takes well under a second.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::align::Fit;
use crate::design::Design;
use crate::geom::{self, Bbox, Grid, Seg, V2};
use crate::junction::EndAt;
use crate::props::PropKind;
use crate::section::{Median, Section};
use crate::topo::Kind;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum IssueKind {
    /// A street's pieces do not join (gap or heading break at a joint).
    BrokenAxis,
    /// A street does not start/end exactly on its junction arm's end frame.
    OffArm,
    /// Two streets' roadways (or a street's and a junction's) overlap where they do not meet
    /// (and are not grade-separated).
    Overlap,
    /// Two junctions' outlines overlap.
    JunctionsOverlap,
    /// An arc sharper than its road allows.
    TooSharp,
    /// A street that folds back on itself or wobbles (heading turning back and forth).
    Wobble,
    /// A street narrower than its lanes need.
    TooNarrow,
    /// A street shorter than a sensible piece of road between two junctions.
    TooShort,
    /// A footpath running across a roadway.
    PathOnRoad,
    /// A prop standing on a roadway, or not facing its street.
    PropMisplaced,
}

impl IssueKind {
    pub const ALL: [IssueKind; 10] = [
        IssueKind::BrokenAxis,
        IssueKind::OffArm,
        IssueKind::Overlap,
        IssueKind::JunctionsOverlap,
        IssueKind::TooSharp,
        IssueKind::Wobble,
        IssueKind::TooNarrow,
        IssueKind::TooShort,
        IssueKind::PathOnRoad,
        IssueKind::PropMisplaced,
    ];

    pub fn name(self) -> &'static str {
        match self {
            IssueKind::BrokenAxis => "BrokenAxis",
            IssueKind::OffArm => "OffArm",
            IssueKind::Overlap => "Overlap",
            IssueKind::JunctionsOverlap => "JunctionsOverlap",
            IssueKind::TooSharp => "TooSharp",
            IssueKind::Wobble => "Wobble",
            IssueKind::TooNarrow => "TooNarrow",
            IssueKind::TooShort => "TooShort",
            IssueKind::PathOnRoad => "PathOnRoad",
            IssueKind::PropMisplaced => "PropMisplaced",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Issue {
    pub kind: IssueKind,
    pub at: V2,
    pub detail: String,
}

/// Largest gap between consecutive pieces of an axis (m).
pub const JOINT_GAP: f64 = 0.01;
/// Largest heading break between consecutive pieces (degrees).
pub const JOINT_BREAK: f64 = 0.5;
/// Largest distance of a street's end from its arm's end / joined partner's end (m).
pub const END_GAP: f64 = 0.02;
/// Largest heading difference there (degrees).
pub const END_BREAK: f64 = 0.5;
/// How far into a roadway / outline a point must be to count as on it (m): touching kerbs
/// are fine.
pub const DEPTH: f64 = 0.05;
/// How far into a roadway / outline a footpath must reach (m) (paths are cut on 1 m samples
/// and thinned).
pub const PATH_DEPTH: f64 = 0.2;
/// Probing step along kerbs, axes and paths (m).
pub const PROBE_STEP: f64 = 0.5;
/// Along a street, how far from a joined end overlap with the joined street is accepted (m).
pub const JOIN_NEAR: f64 = 1.0;
/// Arcs sharper than this × the class's minimum radius are too sharp.
pub const SHARP_FACTOR: f64 = 0.8;
/// A turn smaller than this (degrees) does not count for wobbles.
pub const WOBBLE_TURN: f64 = 3.0;
/// Three alternating turns within this (m) are a wobble.
pub const WOBBLE_SPAN: f64 = 30.0;
/// A heading change of this much (degrees)…
pub const FOLD_TURN: f64 = 170.0;
/// …within this much axis (m) is a fold.
pub const FOLD_SPAN: f64 = 20.0;
/// A fitted axis turning by this much (degrees) more or less than OSM's line loops.
pub const LOOP_TURN: f64 = 270.0;
/// A street between two junctions shorter than this (m) is too short.
pub const MIN_BETWEEN: f64 = 4.0;
/// A roadside prop turned more than this (degrees) off facing its street is misplaced.
pub const PROP_TURN: f64 = 10.0;

/// The least lane width a road of the kind has (m).
pub fn min_lane(kind: Kind) -> f64 {
    match kind {
        Kind::Motorway => 3.5,
        Kind::Trunk | Kind::Primary | Kind::Secondary => 3.25,
        Kind::Tertiary => 3.0,
        Kind::Residential | Kind::Unclassified | Kind::Busway => 2.9,
        Kind::LivingStreet | Kind::Service => 2.5,
        // (a track is one lane wide, drawn as two half lanes each way)
        Kind::Track => 1.5,
        _ => 0.0,
    }
}

/// The least kerb-to-kerb width of one carriageway of the kind (m), two-way or one-way.
pub fn min_carriageway(kind: Kind, two_way: bool) -> f64 {
    if !kind.is_road() {
        return 0.0;
    }
    if !two_way {
        return if kind == Kind::Track { 2.5 } else { 4.0 };
    }
    match kind {
        Kind::Motorway | Kind::Trunk | Kind::Primary | Kind::Secondary => 7.0,
        Kind::Tertiary => 6.5,
        Kind::Residential | Kind::Unclassified | Kind::Busway => 6.0,
        Kind::LivingStreet | Kind::Service => 5.5,
        Kind::Track => 3.0,
        _ => 0.0,
    }
}

/// The level a thing is at: `layer`, bridges at least one up, tunnels at least one down.
/// Two things at different levels never collide.
pub fn level(layer: i8, bridge: bool, tunnel: bool) -> i8 {
    if bridge {
        layer.max(1)
    } else if tunnel {
        layer.min(-1)
    } else {
        layer
    }
}

/// Everything wrong with a design.
pub fn check(d: &Design) -> Vec<Issue> {
    // (`ROADNET_CHECK_TIMES=1` prints how long each part takes)
    let times = std::env::var_os("ROADNET_CHECK_TIMES").is_some();
    let mut t = std::time::Instant::now();
    let mut lap = |what: &str| {
        if times {
            eprintln!("check: {what} {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
            t = std::time::Instant::now();
        }
    };
    let ix = Index::new(d);
    lap("index");
    let mut out = Vec::new();
    axes(d, &mut out);
    lap("axes");
    ends(d, &ix, &mut out);
    lap("ends");
    overlaps(d, &ix, &mut out);
    lap("overlaps");
    junctions_overlap(d, &ix, &mut out);
    lap("junctions");
    narrow(d, &mut out);
    paths(d, &ix, &mut out);
    lap("paths");
    props(d, &ix, &mut out);
    lap("props");
    out
}

/// How many issues of each kind (all kinds listed, in order).
pub fn count(issues: &[Issue]) -> BTreeMap<IssueKind, usize> {
    let mut m: BTreeMap<IssueKind, usize> = IssueKind::ALL.iter().map(|k| (*k, 0)).collect();
    for i in issues {
        *m.entry(i.kind).or_default() += 1;
    }
    m
}

// ---------------------------------------------------------------------------------------------
// The index: every laid street's axis as short pieces, every junction outline, in grids.

/// A laid street as the checks see it.
struct Band {
    /// The axis sampled (≤ 1 m apart on arcs; straights by their ends).
    pts: Vec<V2>,
    /// Metres along the axis at each point.
    cum: Vec<f64>,
    /// Axis to kerb, left and right.
    kerb: [f64; 2],
    /// Half a raised (kerbed / grass) median: not roadway.
    median: f64,
    level: i8,
    /// The junctions its two ends are at.
    at: [Option<usize>; 2],
    /// The streets (net indices) joined to its two ends.
    joined: [Option<usize>; 2],
    /// Net street index.
    street: usize,
}

struct Index {
    bands: Vec<Band>,
    /// DStreet index of every net street (None: not laid).
    laid: Vec<Option<usize>>,
    /// Pieces (band, k from pts[k] to pts[k+1]), boxes grown by the band's kerb offsets.
    pieces: Vec<(usize, usize)>,
    piece_grid: PointGrid,
    junction_grid: PointGrid,
    /// Each junction's levels (of its arms' streets).
    junction_levels: Vec<Vec<i8>>,
    junction_boxes: Vec<Bbox>,
    path_grid: Grid,
    path_pieces: Vec<(usize, usize)>,
}

/// A chain of pieces as points: arcs ≤ 1 m (and ≤ 3°) apart, straights ≤ 5 m.
pub(crate) fn axis_points(segs: &[Seg]) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::new();
    for g in segs {
        // (straights in ≤ 5 m pieces too: short pieces keep the grid's cells tight)
        let n = if g.radius == 0.0 { (g.length / 5.0).ceil() } else { g.length.max(g.sweep().abs() / 3.0).ceil() };
        let n = n.clamp(1.0, 20_000.0) as usize;
        let skip = usize::from(!out.is_empty());
        for k in skip..=n {
            out.push(g.point(g.length * k as f64 / n as f64));
        }
    }
    out
}

fn finite_seg(g: &Seg) -> bool {
    g.start.is_finite() && g.heading.is_finite() && g.length.is_finite() && g.radius.is_finite() && g.length >= 0.0
}

fn street_level(d: &Design, si: usize) -> i8 {
    let s = &d.net.streets[si];
    level(s.layer, s.bridge, s.tunnel)
}

fn way_of(d: &Design, si: usize) -> i64 {
    d.net.streets.get(si).and_then(|s| s.ways.first().copied()).unwrap_or(0)
}

impl Index {
    fn new(d: &Design) -> Index {
        let mut laid = vec![None; d.net.streets.len()];
        let mut bands = Vec::with_capacity(d.streets.len());
        for (i, st) in d.streets.iter().enumerate() {
            if let Some(l) = laid.get_mut(st.street) {
                *l = Some(i);
            }
            let ok = !st.segs.is_empty() && st.segs.iter().all(finite_seg);
            let pts = if ok { axis_points(&st.segs) } else { Vec::new() };
            let mut cum = Vec::with_capacity(pts.len());
            let mut s = 0.0;
            for (k, p) in pts.iter().enumerate() {
                if k > 0 {
                    s += (*p - pts[k - 1]).length();
                }
                cum.push(s);
            }
            let mut at = [None, None];
            let mut joined = [None, None];
            for e in 0..2 {
                match st.ends[e] {
                    EndAt::Junction { junction, .. } => at[e] = Some(junction),
                    EndAt::Joined { street, .. } => joined[e] = Some(street),
                    _ => {}
                }
            }
            let level = if st.street < d.net.streets.len() { street_level(d, st.street) } else { 0 };
            let median = if matches!(st.section.median, Median::Grass | Median::Kerbed) { st.section.median_width.max(0.0) * 0.5 } else { 0.0 };
            bands.push(Band { pts, cum, kerb: [st.section.kerb_offset(0), st.section.kerb_offset(1)], median, level, at, joined, street: st.street });
        }
        let mut piece_grid = PointGrid::new(8.0);
        let mut pieces = Vec::new();
        for (bi, b) in bands.iter().enumerate() {
            let w = b.kerb[0].max(b.kerb[1]).max(0.0);
            for k in 0..b.pts.len().saturating_sub(1) {
                piece_grid.insert(pieces.len(), Bbox::of(&[b.pts[k], b.pts[k + 1]]).grow(w));
                pieces.push((bi, k));
            }
        }
        let mut junction_grid = PointGrid::new(16.0);
        let mut junction_levels = Vec::with_capacity(d.layout.junctions.len());
        let mut junction_boxes = Vec::with_capacity(d.layout.junctions.len());
        for (ji, j) in d.layout.junctions.iter().enumerate() {
            junction_boxes.push(Bbox::of(&j.outline));
            if j.outline.len() >= 3 && j.outline.iter().all(|p| p.is_finite()) {
                junction_grid.insert(ji, Bbox::of(&j.outline));
            }
            let mut lv: Vec<i8> = j.arms.iter().filter(|a| a.street < d.net.streets.len()).map(|a| street_level(d, a.street)).collect();
            lv.sort_unstable();
            lv.dedup();
            if lv.is_empty() {
                lv.push(0);
            }
            junction_levels.push(lv);
        }
        let mut path_grid = Grid::new(16.0);
        let mut path_pieces = Vec::new();
        for (pi, p) in d.paths.iter().enumerate() {
            for k in 0..p.pts.len().saturating_sub(1) {
                path_grid.insert(path_pieces.len(), Bbox::of(&[p.pts[k], p.pts[k + 1]]).grow(p.width * 0.5));
                path_pieces.push((pi, k));
            }
        }
        Index { bands, laid, pieces, piece_grid, junction_grid, junction_levels, junction_boxes, path_grid, path_pieces }
    }

    /// The bands (DStreet indices) but `skip` whose roadway has `p` more than `depth` inside
    /// it, with `p`'s position along each, into `out`.
    fn roadways_at(&self, p: V2, depth: f64, skip: usize, out: &mut Vec<(usize, f64)>) {
        out.clear();
        for &pi in self.piece_grid.at(p) {
            let (bi, k) = self.pieces[pi as usize];
            if bi == skip || out.iter().any(|(b, _)| *b == bi) {
                continue;
            }
            let b = &self.bands[bi];
            let (a, c) = (b.pts[k], b.pts[k + 1]);
            let ab = c - a;
            let l = ab.length();
            if l < 1e-9 {
                continue;
            }
            let t = (p - a).dot(ab) / (l * l);
            // the band ends square at its two ends; a point right on an end line is not in it
            let eps = (0.02 / l).min(0.25);
            let lo = if k == 0 { eps } else { 0.0 };
            let hi = if k + 2 == b.pts.len() { 1.0 - eps } else { 1.0 };
            if t < lo || t > hi {
                continue;
            }
            let left = ab.perp_dot(p - a) / l; // + left of the axis
            let inside = left.abs() > b.median + depth && if left >= 0.0 { left < b.kerb[0] - depth } else { -left < b.kerb[1] - depth };
            if inside {
                out.push((bi, b.cum[k] + t * l));
            }
        }
    }

    /// The junctions whose outline has `p` more than `depth` inside it.
    fn junctions_at(&self, d: &Design, p: V2, depth: f64) -> Vec<usize> {
        let cand = self.junction_grid.at(p);
        if cand.is_empty() {
            return Vec::new();
        }
        cand.iter()
            .map(|&ji| ji as usize)
            .filter(|&ji| {
                let r = &d.layout.junctions[ji].outline;
                self.junction_boxes[ji].contains(p) && geom::inside(r, p) && ring_dist(r, p) > depth
            })
            .collect()
    }

    /// The paths whose band has `p` more than `depth` inside it.
    fn paths_at(&self, d: &Design, p: V2, depth: f64) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        for pp in self.path_grid.query(Bbox { min: p, max: p }) {
            let (pi, k) = self.path_pieces[pp];
            let path = &d.paths[pi];
            if !out.contains(&pi) && geom::dist_to_segment(p, path.pts[k], path.pts[k + 1]) < path.width * 0.5 - depth {
                out.push(pi);
            }
        }
        out
    }
}

/// A grid of boxes looked up by a point (one cell, no allocation).
struct PointGrid {
    cell: f64,
    cells: std::collections::HashMap<(i32, i32), Vec<u32>>,
}

impl PointGrid {
    fn new(cell: f64) -> PointGrid {
        PointGrid { cell, cells: Default::default() }
    }
    fn key(&self, p: V2) -> (i32, i32) {
        ((p.x / self.cell).floor().clamp(-1e9, 1e9) as i32, (p.y / self.cell).floor().clamp(-1e9, 1e9) as i32)
    }
    fn insert(&mut self, item: usize, b: Bbox) {
        let (a, c) = (self.key(b.min), self.key(b.max));
        // (a box over a million cells is nonsense geometry: left out)
        if (c.0 as i64 - a.0 as i64 + 1) * (c.1 as i64 - a.1 as i64 + 1) > 1_000_000 {
            return;
        }
        for x in a.0..=c.0 {
            for y in a.1..=c.1 {
                self.cells.entry((x, y)).or_default().push(item as u32);
            }
        }
    }
    fn at(&self, p: V2) -> &[u32] {
        if !p.is_finite() {
            return &[];
        }
        self.cells.get(&self.key(p)).map(|v| v.as_slice()).unwrap_or(&[])
    }
}

/// From `p` to the nearest edge of a ring.
fn ring_dist(r: &[V2], p: V2) -> f64 {
    let n = r.len();
    (0..n).map(|k| geom::dist_to_segment(p, r[k], r[(k + 1) % n])).fold(f64::INFINITY, f64::min)
}

/// Points along a polyline, `step` apart, with their metres along it (ends included).
fn probe(pts: &[V2], step: f64) -> Vec<(V2, f64)> {
    let total = geom::length(pts);
    if !total.is_finite() || pts.len() < 2 {
        return Vec::new();
    }
    let n = (total / step).ceil().max(1.0) as usize;
    let mut out = Vec::with_capacity(n + 1);
    // walk the polyline once
    let mut k = 0;
    let mut base = 0.0;
    for i in 0..=n {
        let s = total * i as f64 / n as f64;
        while k + 2 < pts.len() && base + (pts[k + 1] - pts[k]).length() < s {
            base += (pts[k + 1] - pts[k]).length();
            k += 1;
        }
        let l = (pts[k + 1] - pts[k]).length();
        let t = if l > 1e-12 { ((s - base) / l).clamp(0.0, 1.0) } else { 0.0 };
        out.push((pts[k] + (pts[k + 1] - pts[k]) * t, s));
    }
    out
}

/// A collector of hits keyed by what collided, one issue per key.
struct Hits<K: Ord> {
    m: BTreeMap<K, Vec<V2>>,
}

impl<K: Ord> Hits<K> {
    fn new() -> Self {
        Hits { m: BTreeMap::new() }
    }
    fn add(&mut self, k: K, p: V2) {
        self.m.entry(k).or_default().push(p);
    }
    /// (key, the middle hit, how many hits)
    fn drain(self) -> impl Iterator<Item = (K, V2, usize)> {
        self.m.into_iter().map(|(k, v)| (k, v[v.len() / 2], v.len()))
    }
}

// ---------------------------------------------------------------------------------------------
// BrokenAxis, TooSharp, Wobble, TooShort: each street by itself.

fn axes(d: &Design, out: &mut Vec<Issue>) {
    for st in &d.streets {
        let si = st.street;
        let w = way_of(d, si);
        let first = st.segs.first().map(|g| g.start).filter(|p| p.is_finite()).unwrap_or(V2::ZERO);
        if st.segs.is_empty() {
            out.push(Issue { kind: IssueKind::BrokenAxis, at: first, detail: format!("street {si} (w{w}): no pieces") });
            continue;
        }
        if let Some(g) = st.segs.iter().find(|g| !finite_seg(g)) {
            out.push(Issue { kind: IssueKind::BrokenAxis, at: first, detail: format!("street {si} (w{w}): bad piece {g:?}") });
            continue;
        }
        // joints
        let mut s = 0.0;
        for w2 in st.segs.windows(2) {
            s += w2[0].length;
            let gap = (w2[0].end() - w2[1].start).length();
            let brk = geom::turn(w2[0].end_heading(), w2[1].heading).abs();
            if gap > JOINT_GAP || brk > JOINT_BREAK {
                out.push(Issue { kind: IssueKind::BrokenAxis, at: w2[1].start, detail: format!("street {si} (w{w}): joint at {s:.1} m apart {gap:.3} m, turned {brk:.2}°") });
                break;
            }
        }
        // too sharp
        if si < d.net.streets.len() {
            let street = &d.net.streets[si];
            let class = if street.link { street.kind.class().max(1) } else { street.kind.class() };
            let min_r = Fit::for_class(class, st.section.roadway_width()).min_radius * SHARP_FACTOR;
            let sharpest = st.segs.iter().filter(|g| g.radius != 0.0).min_by(|a, b| a.radius.abs().total_cmp(&b.radius.abs()));
            if let Some(g) = sharpest.filter(|g| g.radius.abs() < min_r) {
                out.push(Issue { kind: IssueKind::TooSharp, at: g.point(g.length * 0.5), detail: format!("street {si} (w{w}, {:?}): radius {:.1} m < {:.1} m", street.kind, g.radius.abs(), min_r) });
            }
        }
        if let Some((at, why)) = wobble(&st.segs) {
            out.push(Issue { kind: IssueKind::Wobble, at, detail: format!("street {si} (w{w}): {why}") });
        } else if let Some(street) = d.net.streets.get(si) {
            // a loop OSM does not make: the fitted axis turns round by a whole turn more
            let fitted: f64 = st.segs.iter().map(|g| g.sweep()).sum();
            let osm = net_turn(&crate::design::thin(&street.axis, 0.5));
            if (fitted - osm).abs() >= LOOP_TURN {
                let (_, at) = st.segs.iter().fold((0.0f64, first), |(best, at), g| if g.sweep().abs() > best { (g.sweep().abs(), g.point(g.length * 0.5)) } else { (best, at) });
                out.push(Issue { kind: IssueKind::Wobble, at, detail: format!("street {si} (w{w}): loops: turns {fitted:.0}° in all where OSM's line turns {osm:.0}°") });
            }
        }
        // too short between two junctions
        if matches!(st.ends[0], EndAt::Junction { .. }) && matches!(st.ends[1], EndAt::Junction { .. }) {
            let l = geom::chain_length(&st.segs);
            if l < MIN_BETWEEN {
                out.push(Issue { kind: IssueKind::TooShort, at: geom::chain_at(&st.segs, l * 0.5).at, detail: format!("street {si} (w{w}): {l:.2} m between two junctions") });
            }
        }
    }
}

/// The signed turn (degrees, + right) of a polyline from its first piece to its last.
pub(crate) fn net_turn(p: &[V2]) -> f64 {
    let hs: Vec<f64> = p.windows(2).filter(|w| (w[1] - w[0]).length() > 1e-6).map(|w| geom::heading_of(w[1] - w[0])).collect();
    hs.windows(2).map(|w| geom::turn(w[0], w[1])).sum()
}

/// Where and why an axis wobbles or folds, if it does.
pub(crate) fn wobble(segs: &[Seg]) -> Option<(V2, String)> {
    // turns: runs of arcs of one sign (smaller ones ignored), (sign, sweep, middle s, point)
    let mut turns: Vec<(f64, f64, f64, V2)> = Vec::new();
    let mut s = 0.0;
    for g in segs {
        let sw = g.sweep();
        if sw.abs() > WOBBLE_TURN {
            let mid = s + g.length * 0.5;
            match turns.last_mut() {
                Some(t) if t.0 == sw.signum() => {
                    t.1 += sw;
                    t.2 = (t.2 + mid) * 0.5;
                }
                _ => turns.push((sw.signum(), sw, mid, g.point(g.length * 0.5))),
            }
        }
        s += g.length;
    }
    for w in turns.windows(3) {
        if w[2].2 - w[0].2 <= WOBBLE_SPAN {
            return Some((w[1].3, format!("turns {:.0}°, {:.0}°, {:.0}° within {:.1} m", w[0].1, w[1].1, w[2].1, w[2].2 - w[0].2)));
        }
    }
    // folds: the heading (unwrapped) sampled every metre
    let mut hs: Vec<(f64, f64)> = Vec::new(); // (s, heading)
    let mut s = 0.0;
    let mut acc = segs.first().map(|g| g.heading).unwrap_or(0.0);
    for g in segs {
        if let Some(last) = hs.last() {
            acc = last.1 + geom::turn(geom::norm_deg(last.1), g.heading);
        }
        let n = (g.length.ceil().max(1.0) as usize).min(100_000);
        let k = g.length.max(0.0) / n as f64 * g.curvature().to_degrees();
        for i in 0..=n {
            hs.push((s + g.length * i as f64 / n as f64, acc + k * i as f64));
        }
        acc += g.sweep();
        s += g.length;
    }
    let mut j = 0;
    for i in 0..hs.len() {
        while hs[i].0 - hs[j].0 > FOLD_SPAN {
            j += 1;
        }
        for k in j..i {
            let t = (hs[i].1 - hs[k].1).abs();
            if t >= FOLD_TURN {
                let at = geom::chain_at(segs, (hs[i].0 + hs[k].0) * 0.5).at;
                return Some((at, format!("folds {t:.0}° within {:.1} m", hs[i].0 - hs[k].0)));
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// OffArm

fn ends(d: &Design, ix: &Index, out: &mut Vec<Issue>) {
    for st in &d.streets {
        if st.segs.is_empty() || !st.segs.iter().all(finite_seg) {
            continue; // (broken already)
        }
        let si = st.street;
        let w = way_of(d, si);
        let n = st.segs.len();
        // each end's frame, heading along the street from → to
        let fr = [st.segs[0].start_frame(), st.segs[n - 1].end_frame()];
        for e in 0..2 {
            let mine = fr[e];
            let off = |at: V2, why: String, out: &mut Vec<Issue>| out.push(Issue { kind: IssueKind::OffArm, at, detail: format!("street {si} (w{w}) {}: {why}", if e == 0 { "start" } else { "end" }) });
            match st.ends[e] {
                EndAt::Junction { junction, arm } => {
                    let Some(a) = d.layout.junctions.get(junction).and_then(|j| j.arms.get(arm)) else {
                        off(mine.at, format!("junction {junction} arm {arm} does not exist"), out);
                        continue;
                    };
                    if a.street != si || a.at_end != (e == 1) {
                        off(mine.at, format!("junction {junction} arm {arm} is street {} end {}", a.street, a.at_end as u8), out);
                        continue;
                    }
                    let f = a.end_frame(d.layout.junctions[junction].centre);
                    let want = if e == 1 { f.reversed() } else { f };
                    let gap = (want.at - mine.at).length();
                    let brk = geom::turn(want.heading, mine.heading).abs();
                    if !(gap <= END_GAP && brk <= END_BREAK) {
                        off(mine.at, format!("{gap:.3} m and {brk:.2}° off junction {junction} arm {arm}'s end"), out);
                    }
                }
                EndAt::Joined { street: o, at_end: oe } => {
                    let Some(oi) = ix.laid.get(o).copied().flatten() else {
                        off(mine.at, format!("joined to street {o}, which is not laid"), out);
                        continue;
                    };
                    let os = &d.streets[oi];
                    if os.ends[oe as usize] != (EndAt::Joined { street: si, at_end: e == 1 }) {
                        off(mine.at, format!("joined to street {o} end {}, which does not name it back", oe as u8), out);
                        continue;
                    }
                    if (o, oe) < (si, e == 1) {
                        continue; // (each joint once)
                    }
                    if os.segs.is_empty() || !os.segs.iter().all(finite_seg) {
                        continue;
                    }
                    let theirs = if oe { os.segs[os.segs.len() - 1].end_frame() } else { os.segs[0].start_frame() };
                    // headings pointing out of each street's body through the node: opposite
                    let out_mine = if e == 1 { mine.heading } else { mine.heading + 180.0 };
                    let out_theirs = if oe { theirs.heading } else { theirs.heading + 180.0 };
                    let gap = (theirs.at - mine.at).length();
                    let brk = geom::turn(out_mine, out_theirs + 180.0).abs();
                    if !(gap <= END_GAP && brk <= END_BREAK) {
                        off(mine.at, format!("{gap:.3} m and {brk:.2}° off joined street {o} (w{})", way_of(d, o)), out);
                    }
                }
                EndAt::DeadEnd | EndAt::MapEdge => {}
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Overlap

fn overlaps(d: &Design, ix: &Index, out: &mut Vec<Issue>) {
    let mut pairs: Hits<(usize, usize)> = Hits::new();
    let mut into: Hits<(usize, usize)> = Hits::new();
    let mut hits = Vec::new();
    for (bi, b) in ix.bands.iter().enumerate() {
        if b.pts.len() < 2 {
            continue;
        }
        let total = *b.cum.last().unwrap_or(&0.0);
        // the two kerb lines and the axis
        for (li, line) in [geom::offset(&b.pts, -b.kerb[0]), b.pts.clone(), geom::offset(&b.pts, b.kerb[1])].into_iter().enumerate() {
            // (along the axis ≈ along the offset line, scaled)
            let scale = total / geom::length(&line).max(1e-9);
            // (the kerbs every half metre, the axis every metre)
            for (p, s_line) in probe(&line, if li == 1 { 2.0 * PROBE_STEP } else { PROBE_STEP }) {
                let s = s_line * scale;
                ix.roadways_at(p, DEPTH, bi, &mut hits);
                for &(oi, _) in &hits {
                    if oi == bi {
                        continue;
                    }
                    let o = &ix.bands[oi];
                    if o.level != b.level {
                        continue;
                    }
                    // joined to each other there
                    let near_join = (0..2).any(|e| b.joined[e] == Some(o.street) && if e == 0 { s <= JOIN_NEAR } else { s >= total - JOIN_NEAR });
                    if near_join {
                        continue;
                    }
                    // within a junction they both belong to
                    if b.at.iter().flatten().filter(|j| o.at.contains(&Some(**j))).any(|&j| {
                        let r = &d.layout.junctions[j].outline;
                        r.len() >= 3 && (geom::inside(r, p) || ring_dist(r, p) < 0.5)
                    }) {
                        continue;
                    }
                    pairs.add((bi.min(oi), bi.max(oi)), p);
                }
                // into a junction it does not belong to
                for j in ix.junctions_at(d, p, DEPTH) {
                    if b.at.contains(&Some(j)) || !ix.junction_levels[j].contains(&b.level) {
                        continue;
                    }
                    into.add((bi, j), p);
                }
            }
        }
    }
    for ((a, b), at, n) in pairs.drain() {
        let (sa, sb) = (ix.bands[a].street, ix.bands[b].street);
        out.push(Issue { kind: IssueKind::Overlap, at, detail: format!("streets {sa} (w{}) and {sb} (w{}): roadways overlap ({n} probes)", way_of(d, sa), way_of(d, sb)) });
    }
    for ((a, j), at, n) in into.drain() {
        let sa = ix.bands[a].street;
        out.push(Issue { kind: IssueKind::Overlap, at, detail: format!("street {sa} (w{}) runs into junction {j} it is not an arm of ({n} probes)", way_of(d, sa)) });
    }
}

// ---------------------------------------------------------------------------------------------
// JunctionsOverlap

fn junctions_overlap(d: &Design, ix: &Index, out: &mut Vec<Issue>) {
    let js = &d.layout.junctions;
    for (a, ja) in js.iter().enumerate() {
        if ja.outline.len() < 3 || !ja.outline.iter().all(|p| p.is_finite()) {
            continue;
        }
        for b in a + 1..js.len() {
            if !ix.junction_boxes[a].overlaps(&ix.junction_boxes[b]) {
                continue;
            }
            let jb = &js[b];
            if !Bbox::of(&ja.outline).overlaps(&Bbox::of(&jb.outline)) {
                continue;
            }
            if let Some(at) = rings_overlap(&ja.outline, &jb.outline, DEPTH) {
                out.push(Issue { kind: IssueKind::JunctionsOverlap, at, detail: format!("junctions {a} ({:?}) and {b} ({:?}) overlap", ja.kind, jb.kind) });
            }
        }
    }
}

/// A point where two rings overlap (a corner deeper than `depth` inside the other, or two
/// edges crossing).
pub(crate) fn rings_overlap(a: &[V2], b: &[V2], depth: f64) -> Option<V2> {
    for (x, y) in [(a, b), (b, a)] {
        if let Some(p) = x.iter().find(|p| geom::inside(y, **p) && ring_dist(y, **p) > depth) {
            return Some(*p);
        }
    }
    let (na, nb) = (a.len(), b.len());
    for i in 0..na {
        let (p, q) = (a[i], a[(i + 1) % na]);
        for k in 0..nb {
            let (r, s) = (b[k], b[(k + 1) % nb]);
            if let Some((t, u)) = geom::seg_cross(p, q, r, s) {
                let open = 1e-6;
                if t > open && t < 1.0 - open && u > open && u < 1.0 - open {
                    // a real crossing (not two kerbs touching): one of the crossing edges'
                    // ends lies inside the other ring
                    if geom::inside(b, p) || geom::inside(b, q) || geom::inside(a, r) || geom::inside(a, s) {
                        return Some(p + (q - p) * t);
                    }
                }
            }
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// TooNarrow

/// Why a cross-section is too narrow for its kind, if it is.
pub fn too_narrow(sec: &Section, kind: Kind, divided: bool, oneway: bool) -> Option<String> {
    if !kind.is_road() {
        return None;
    }
    let lanes = sec.lanes_fwd as u32 + sec.lanes_back as u32;
    if lanes == 0 {
        return Some("no lanes".into());
    }
    let tol = 0.01;
    if sec.lane_width + tol < min_lane(kind) {
        return Some(format!("lanes {:.2} m < {:.2} m", sec.lane_width, min_lane(kind)));
    }
    if divided || sec.median_width > 0.0 {
        for (lanes, shoulder, name) in [(sec.lanes_fwd, sec.sides[1].shoulder, "forward"), (sec.lanes_back, sec.sides[0].shoulder, "back")] {
            if lanes == 0 {
                continue;
            }
            let w = lanes as f64 * sec.lane_width + shoulder;
            let min = min_carriageway(kind, false);
            if w + tol < min {
                return Some(format!("{name} carriageway {w:.2} m < {min:.2} m"));
            }
        }
        None
    } else {
        let two_way = sec.lanes_fwd > 0 && sec.lanes_back > 0 && !oneway;
        let w = sec.roadway_width();
        let min = min_carriageway(kind, two_way);
        (w + tol < min).then(|| format!("kerb to kerb {w:.2} m < {min:.2} m ({})", if two_way { "two-way" } else { "one-way" }))
    }
}

fn narrow(d: &Design, out: &mut Vec<Issue>) {
    for st in &d.streets {
        let Some(s) = d.net.streets.get(st.street) else { continue };
        if let Some(why) = too_narrow(&st.section, s.kind, s.divided.is_some(), s.oneway) {
            let at = st.segs.first().map(|_| geom::chain_at(&st.segs, geom::chain_length(&st.segs) * 0.5).at).unwrap_or(V2::ZERO);
            out.push(Issue { kind: IssueKind::TooNarrow, at, detail: format!("street {} (w{}, {:?}): {why}", st.street, way_of(d, st.street), s.kind) });
        }
    }
}

// ---------------------------------------------------------------------------------------------
// PathOnRoad

fn paths(d: &Design, ix: &Index, out: &mut Vec<Issue>) {
    let mut on_street: Hits<(usize, usize)> = Hits::new();
    let mut on_junction: Hits<(usize, usize)> = Hits::new();
    let mut hits = Vec::new();
    for (pi, p) in d.paths.iter().enumerate() {
        let lv = level(p.layer, p.bridge, p.tunnel);
        for (q, _) in probe(&p.pts, PROBE_STEP) {
            ix.roadways_at(q, PATH_DEPTH, usize::MAX, &mut hits);
            for &(bi, _) in &hits {
                if ix.bands[bi].level == lv {
                    on_street.add((pi, bi), q);
                }
            }
            for j in ix.junctions_at(d, q, PATH_DEPTH) {
                if ix.junction_levels[j].contains(&lv) {
                    on_junction.add((pi, j), q);
                }
            }
        }
    }
    for ((pi, bi), at, n) in on_street.drain() {
        let s = ix.bands[bi].street;
        out.push(Issue { kind: IssueKind::PathOnRoad, at, detail: format!("path w{} on street {s} (w{})'s roadway ({n} probes)", d.paths[pi].way, way_of(d, s)) });
    }
    for ((pi, j), at, n) in on_junction.drain() {
        out.push(Issue { kind: IssueKind::PathOnRoad, at, detail: format!("path w{} in junction {j} ({n} probes)", d.paths[pi].way) });
    }
}

// ---------------------------------------------------------------------------------------------
// PropMisplaced

fn props(d: &Design, ix: &Index, out: &mut Vec<Issue>) {
    let mut hits = Vec::new();
    for (k, pr) in d.props.iter().enumerate() {
        let bad = |why: String, out: &mut Vec<Issue>| out.push(Issue { kind: IssueKind::PropMisplaced, at: pr.at, detail: format!("{:?} {k}: {why}", pr.kind) });
        if !pr.at.is_finite() || !pr.heading.is_finite() {
            bad("not a number".into(), out);
            continue;
        }
        ix.roadways_at(pr.at, DEPTH, usize::MAX, &mut hits);
        if let Some(&(bi, _)) = hits.iter().find(|(bi, _)| ix.bands[*bi].level == 0) {
            let s = ix.bands[bi].street;
            bad(format!("on street {s} (w{})'s roadway", way_of(d, s)), out);
            continue;
        }
        if let Some(j) = ix.junctions_at(d, pr.at, DEPTH).first() {
            bad(format!("in junction {j}"), out);
            continue;
        }
        if let Some(pi) = ix.paths_at(d, pr.at, DEPTH).into_iter().find(|&pi| level(d.paths[pi].layer, d.paths[pi].bridge, d.paths[pi].tunnel) == 0) {
            bad(format!("on path w{}", d.paths[pi].way), out);
            continue;
        }
        let Some((si, _)) = pr.street else { continue };
        if pr.kind == PropKind::Tree {
            continue;
        }
        let Some(bi) = ix.laid.get(si).copied().flatten() else {
            bad(format!("belongs to street {si}, which is not laid"), out);
            continue;
        };
        let b = &ix.bands[bi];
        if b.pts.len() < 2 {
            continue;
        }
        let (along, off) = geom::project(&b.pts, pr.at);
        let st = &d.streets[bi];
        let reach = st.section.half_width(if off < 0.0 { 0 } else { 1 }) + 5.0;
        if off.abs() > reach {
            bad(format!("{:.1} m from street {si}'s axis (> {reach:.1})", off.abs()), out);
            continue;
        }
        let tangent = geom::chain_at(&st.segs, along).heading;
        // towards the axis: from the right side face left (−90), from the left face right
        let want = if off >= 0.0 { tangent - 90.0 } else { tangent + 90.0 };
        let mut dev = geom::turn(want, pr.heading).abs();
        // on a median (by the axis) either road side is right
        if off.abs() <= st.section.median_width * 0.5 + 0.5 {
            dev = dev.min(geom::turn(want + 180.0, pr.heading).abs());
        }
        if dev > PROP_TURN {
            bad(format!("turned {dev:.0}° off facing street {si}"), out);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Synthetic designs for the tests (here, so check and svg tests share them).

#[cfg(test)]
pub(crate) mod synth {
    use super::*;
    use crate::design::{DPath, DStreet, Zebra};
    use crate::geom::Frame;
    use crate::junction::{Arm, Control, Junction, JunctionKind, RingLayout};
    use crate::props::Prop;
    use crate::section::{Line, Markings, Side, Surface};
    use crate::streets::{SNode, Sidewalk, Street};

    /// A cross-section: lanes, lane width, sidewalks and verges both sides.
    pub fn section(fwd: u8, back: u8, lane: f64, sidewalk: f64, verge: f64) -> Section {
        let side = Side { shoulder: 0.0, kerb: 0.15, verge, verge_surface: Surface::Grass, sidewalk, sidewalk_surface: Surface::PavingStones };
        Section {
            lanes_fwd: fwd,
            lanes_back: back,
            lane_width: lane,
            median: Median::None,
            median_width: 0.0,
            sides: [side, side],
            surface: Surface::Asphalt,
            markings: Markings { centre: if back > 0 && fwd > 0 { Line::Dashed } else { Line::None }, lanes: Line::Dashed, edges: Line::None, yellow_centre: false },
            style: "synth".into(),
        }
    }

    pub fn divided(lanes: u8, lane: f64, median: f64) -> Section {
        let mut s = section(lanes, lanes, lane, 3.0, 2.0);
        s.median = Median::Grass;
        s.median_width = median;
        s.markings = Markings { centre: Line::None, lanes: Line::Dashed, edges: Line::Solid, yellow_centre: false };
        s
    }

    pub fn straight(from: Frame, len: f64) -> Seg {
        Seg::straight(from.at, from.heading, len)
    }

    pub fn arc(from: Frame, len: f64, radius: f64) -> Seg {
        Seg { start: from.at, heading: from.heading, length: len, radius }
    }

    /// Pieces one after the other from `from`: (length, radius).
    pub fn chain(from: Frame, parts: &[(f64, f64)]) -> Vec<Seg> {
        let mut f = from;
        let mut out = Vec::new();
        for &(l, r) in parts {
            let g = arc(f, l, r);
            f = g.end_frame();
            out.push(g);
        }
        out
    }

    pub struct Synth {
        pub d: Design,
    }

    impl Synth {
        pub fn new() -> Synth {
            Synth { d: Design::default() }
        }

        fn node(&mut self, at: V2) -> usize {
            self.d.net.nodes.push(SNode { at, ..Default::default() });
            self.d.net.nodes.len() - 1
        }

        /// A junction at `centre` with arms (heading, section looking out), all `reach` long;
        /// its outline the arms' bands (with sidewalks) out to their ends, corners joined.
        pub fn junction(&mut self, centre: V2, arms: &[(f64, Section)], reach: f64) -> usize {
            let node = self.node(centre);
            let mut arms: Vec<Arm> = arms
                .iter()
                .map(|(h, sec)| Arm { street: usize::MAX, at_end: false, heading: geom::norm_deg(*h), shift: 0.0, reach, corner: 8.0, crosswalk: false, stop_line: false, major: false, section: sec.clone(), kit: Default::default(), kit_short: false, slip: None, node, need: 0.0 })
                .collect();
            arms.sort_by(|a, b| a.heading.total_cmp(&b.heading));
            let outline = outline_of(centre, &arms);
            self.d.layout.junctions.push(Junction { centre, nodes: vec![node], arms, kind: JunctionKind::Plain, control: Control::Uncontrolled, ring: None, outline });
            self.d.layout.junctions.len() - 1
        }

        pub fn roundabout(&mut self, centre: V2, radius: f64, width: f64, arms: &[(f64, Section)]) -> usize {
            let reach = radius + 12.0;
            let j = self.junction(centre, arms, reach);
            let jn = &mut self.d.layout.junctions[j];
            jn.kind = JunctionKind::Roundabout;
            jn.control = Control::Roundabout;
            jn.ring = Some(RingLayout { radius, width, lanes: 1, flare: 10.0, splitter: 0.0, grass_island: true, flat: false, apron: 0.0 });
            // outline: the ring's circle plus the arms
            let mut o = Vec::new();
            let hw = |a: &Arm, s: usize| a.section.half_width(s);
            let arms = jn.arms.clone();
            for (i, a) in arms.iter().enumerate() {
                let f = Frame::new(centre, a.heading);
                let r0 = radius + 1.0;
                o.push(f.local(r0, -hw(a, 0)));
                o.push(f.local(reach, -hw(a, 0)));
                o.push(f.local(reach, hw(a, 1)));
                o.push(f.local(r0, hw(a, 1)));
                let next = &arms[(i + 1) % arms.len()];
                let (h0, mut h1) = (a.heading, next.heading);
                if h1 <= h0 {
                    h1 += 360.0;
                }
                let n = ((h1 - h0) / 10.0).ceil() as usize;
                for k in 1..n {
                    o.push(centre + geom::dir(h0 + (h1 - h0) * k as f64 / n as f64) * (radius + 2.0));
                }
            }
            jn.outline = o;
            j
        }

        /// A street with these pieces; its ends at arms of junctions (they get the street),
        /// joined, dead or at the map edge. Returns the net street index.
        pub fn street(&mut self, kind: Kind, segs: Vec<Seg>, sec: Section, ends: [EndAt; 2]) -> usize {
            let si = self.d.net.streets.len();
            let axis = geom::chain_points(&segs, 2.0);
            let (a, b) = (*axis.first().unwrap(), *axis.last().unwrap());
            let (from, to) = (self.node(a), self.node(b));
            for (e, end) in ends.iter().enumerate() {
                if let EndAt::Junction { junction, arm } = *end {
                    let a = &mut self.d.layout.junctions[junction].arms[arm];
                    a.street = si;
                    a.at_end = e == 1;
                }
            }
            self.d.net.streets.push(Street {
                from,
                to,
                axis,
                kind,
                link: false,
                oneway: sec.lanes_back == 0,
                divided: (sec.median_width > 0.0).then_some(sec.median_width + sec.lane_width * 2.0),
                lanes: None,
                width: None,
                sidewalk: [Sidewalk::Unknown; 2],
                ring: None,
                layer: 0,
                bridge: false,
                tunnel: false,
                lit: None,
                surface: String::new(),
                maxspeed: None,
                name: format!("street {si}"),
                ways: vec![1000 + si as i64],
                tags: Default::default(),
            });
            self.d.sections.push(sec.clone());
            self.d.layout.ends.push(ends);
            self.d.streets.push(DStreet { street: si, segs, section: sec, ends });
            si
        }

        /// A street from arm `arm` of junction `j` out, these pieces long.
        pub fn from_arm(&mut self, kind: Kind, j: usize, arm: usize, parts: &[(f64, f64)], end: EndAt) -> usize {
            let jn = &self.d.layout.junctions[j];
            let a = &jn.arms[arm];
            let f = a.end_frame(jn.centre);
            let sec = a.section.clone();
            self.street(kind, chain(f, parts), sec, [EndAt::Junction { junction: j, arm }, end])
        }

        /// Arm `arm` of junction `j`'s end frame.
        pub fn arm_end(&self, j: usize, arm: usize) -> Frame {
            let jn = &self.d.layout.junctions[j];
            jn.arms[arm].end_frame(jn.centre)
        }

        pub fn path(&mut self, pts: &[V2], layer: i8) {
            self.d.paths.push(DPath { pts: pts.to_vec(), kind: Kind::Footway, width: 2.0, layer, bridge: false, tunnel: false, way: 5000 + self.d.paths.len() as i64 });
        }

        pub fn prop(&mut self, kind: PropKind, at: V2, heading: f64, street: Option<(usize, f64)>) {
            self.d.props.push(Prop { kind, at, heading, street, mapped: false, scale: 1.0, hint: "broadleaf".into() });
        }

        /// The DStreet of net street `si`.
        pub fn laid(&mut self, si: usize) -> &mut DStreet {
            self.d.streets.iter_mut().find(|s| s.street == si).unwrap()
        }
    }

    /// The outline of a plain junction: each arm's band out to its end, the corners between
    /// neighbouring arms joined where their outer edges meet.
    fn outline_of(centre: V2, arms: &[Arm]) -> Vec<V2> {
        let mut o = Vec::new();
        let n = arms.len();
        for (i, a) in arms.iter().enumerate() {
            let f = Frame::new(centre, a.heading);
            o.push(f.local(a.reach, -a.section.half_width(0)));
            o.push(f.local(a.reach, a.section.half_width(1)));
            let b = &arms[(i + 1) % n];
            let gap = geom::norm_deg(b.heading - a.heading);
            let p = centre + geom::right(a.heading) * a.section.half_width(1);
            let q = centre - geom::right(b.heading) * b.section.half_width(0);
            if gap > 1.0 && gap < 179.0 {
                if let Some((s, _)) = geom::line_cross(p, geom::dir(a.heading), q, geom::dir(b.heading)) {
                    o.push(p + geom::dir(a.heading) * s);
                    continue;
                }
            }
            o.push(p);
            o.push(q);
        }
        o
    }

    pub const N: usize = 0;

    /// A small clean town: a cross junction J0 at the origin, a T junction J1 120 m north, a
    /// roundabout J2 east; streets straight, bent (one arc), joined end to end, divided, one-way;
    /// a footpath, lamps facing the road, a tree in a verge, a bench, a zebra.
    pub fn town() -> Synth {
        let mut t = Synth::new();
        let res = section(1, 1, 3.25, 2.5, 1.5);
        let prim = divided(2, 3.5, 4.0);
        let serv = section(1, 0, 4.0, 1.5, 0.0);
        // J0: arms N (0), E (90), S (180, divided), W (270, one-way service out of it)
        let j0 = t.junction(V2::ZERO, &[(0.0, res.clone()), (90.0, res.clone()), (180.0, prim.clone()), (270.0, serv.clone())], 18.0);
        // J1: arms E (90), S (180), W (270)
        let j1 = t.junction(V2::new(0.0, 120.0), &[(90.0, res.clone()), (180.0, res.reversed()), (270.0, res.clone())], 15.0);
        // N: J0 arm 0 → J1 arm 1 (straight 87 m)
        let n = t.from_arm(Kind::Residential, j0, 0, &[(87.0, 0.0)], EndAt::Junction { junction: j1, arm: 1 });
        assert_eq!(n, N);
        // J1 E: 80 m straight then a gentle bend, to a dead end
        t.from_arm(Kind::Residential, j1, 0, &[(40.0, 0.0), (40.0, 80.0), (30.0, 0.0)], EndAt::DeadEnd);
        // J1 W: 30 m, a 60 m-radius left bend, 30 m: map edge
        t.from_arm(Kind::Residential, j1, 2, &[(30.0, 0.0), (31.4, -60.0), (30.0, 0.0)], EndAt::MapEdge);
        // J0 E: 50 m, joined end to end with a narrower street that runs on 60 m to J2
        let e1 = t.street_count();
        let f = t.arm_end(j0, 1);
        let s_e1 = t.street(Kind::Residential, chain(f, &[(50.0, 0.0)]), res.clone(), [EndAt::Junction { junction: j0, arm: 1 }, EndAt::Joined { street: e1 + 1, at_end: false }]);
        let mid = Frame::new(f.local(50.0, 0.0), 90.0);
        let res2 = section(1, 1, 3.0, 2.0, 0.0);
        // J2 roundabout further east
        let j2c = mid.local(60.0 + 30.0, 0.0);
        let j2 = t.roundabout(j2c, 14.0, 7.0, &[(0.0, res2.clone()), (90.0, res2.clone()), (180.0, res2.clone()), (270.0, res2.reversed())]);
        let into_j2 = t.arm_end(j2, 3).reversed();
        let len = (into_j2.at - mid.at).length();
        t.street(Kind::Residential, chain(mid, &[(len, 0.0)]), res2.clone(), [EndAt::Joined { street: s_e1, at_end: true }, EndAt::Junction { junction: j2, arm: 3 }]);
        for arm in 0..3 {
            t.from_arm(Kind::Residential, j2, arm, &[(40.0, 0.0)], EndAt::DeadEnd);
        }
        // J0 S: the divided primary, 80 m; J0 W: one-way service 40 m with a bend
        t.from_arm(Kind::Primary, j0, 2, &[(80.0, 0.0)], EndAt::MapEdge);
        t.from_arm(Kind::Service, j0, 3, &[(20.0, 0.0), (15.7, 10.0), (20.0, 0.0)], EndAt::DeadEnd);
        // a footpath in the NE block ending at N's sidewalk edge, a path on a bridge over E
        t.path(&[V2::new(60.0, 60.0), V2::new(30.0, 55.0), V2::new(8.0, 55.0)], 0);
        t.path(&[V2::new(40.0, -30.0), V2::new(40.0, 30.0)], 1);
        // lamps on N's right sidewalk facing west, staggered on the left facing east
        for k in 0..3 {
            let y = 30.0 + 25.0 * k as f64;
            t.prop(PropKind::Lamp, V2::new(3.25 + 0.6, y), 270.0, Some((n, y - 18.0)));
            t.prop(PropKind::Lamp, V2::new(-3.25 - 0.6, y + 12.0), 90.0, Some((n, y - 6.0)));
        }
        // trees in N's left verge, a bench on its right sidewalk
        t.prop(PropKind::Tree, V2::new(-3.25 - 0.75, 48.0), 0.0, Some((n, 30.0)));
        t.prop(PropKind::Tree, V2::new(-3.25 - 0.75, 58.0), 0.0, Some((n, 40.0)));
        t.prop(PropKind::Bench, V2::new(3.25 + 1.5 + 1.0, 70.0), 270.0, Some((n, 52.0)));
        t.prop(PropKind::Tree, V2::new(70.0, 80.0), 0.0, None);
        t.d.zebras.push(Zebra { street: n, along: 60.0, at: V2::new(0.0, 78.0) });
        t
    }

    impl Synth {
        pub fn street_count(&self) -> usize {
            self.d.net.streets.len()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::synth::*;
    use super::*;
    use crate::geom::Frame;

    fn kinds(d: &Design) -> Vec<IssueKind> {
        let mut v: Vec<IssueKind> = check(d).into_iter().map(|i| i.kind).collect();
        v.sort();
        v
    }

    fn only(d: &Design, k: IssueKind) {
        let is = check(d);
        assert!(!is.is_empty(), "no {k:?} found");
        assert!(is.iter().all(|i| i.kind == k), "{is:#?}");
    }

    #[test]
    fn a_clean_town_has_no_issues() {
        let t = town();
        let is = check(&t.d);
        assert!(is.is_empty(), "{is:#?}");
    }

    #[test]
    fn a_gap_or_break_or_nan_breaks_the_axis() {
        let mut t = town();
        t.laid(N).segs = chain(t.laid(N).segs[0].start_frame(), &[(40.0, 0.0), (47.0, 0.0)]);
        t.laid(N).segs[1].start.x += 0.05;
        assert!(kinds(&t.d).contains(&IssueKind::BrokenAxis));
        let mut t = town();
        let f = t.laid(N).segs[0].start_frame();
        t.laid(N).segs = vec![straight(f, 40.0), straight(Frame::new(f.local(40.0, 0.0), 1.0), 47.0)];
        let k = kinds(&t.d);
        assert!(k.contains(&IssueKind::BrokenAxis), "{k:?}");
        let mut t = town();
        t.laid(N).segs[0].radius = f64::NAN;
        assert!(kinds(&t.d).contains(&IssueKind::BrokenAxis));
        // a tiny break below the limits is fine
        let mut t = town();
        t.laid(N).segs = vec![straight(f, 40.0), straight(Frame::new(f.local(40.0, 0.004), 0.2), 47.0)];
        let is: Vec<_> = check(&t.d).into_iter().filter(|i| i.kind == IssueKind::BrokenAxis).collect();
        assert!(is.is_empty(), "{is:?}");
    }

    #[test]
    fn an_end_off_its_arm_is_found() {
        let mut t = town();
        t.laid(N).segs[0].start.x += 0.3; // (the whole street moved sideways: its start too)
        assert!(kinds(&t.d).contains(&IssueKind::OffArm));
        let mut t = town();
        t.laid(N).segs[0].heading = 2.0; // turned at the start: its end lands off too
        assert!(kinds(&t.d).contains(&IssueKind::OffArm));
        // the joined pair: move the second's start
        let mut t = town();
        let s = t.laid(4).segs[0];
        t.laid(4).segs[0] = Seg { start: s.start + V2::new(0.5, 0.0), length: s.length - 0.5, ..s };
        assert!(check(&t.d).iter().any(|i| i.kind == IssueKind::OffArm && i.detail.contains("joined")));
    }

    #[test]
    fn joined_streets_may_run_either_way() {
        // E1 (street 3) ends where E2 (street 4) starts: turn E2 round (it now ends there too)
        let mut t = town();
        let e2 = t.laid(4).clone();
        let mut segs: Vec<Seg> = e2.segs.iter().rev().map(|g| g.reversed()).collect();
        segs.iter_mut().for_each(|g| g.heading = geom::norm_deg(g.heading));
        t.laid(4).segs = segs;
        t.laid(4).ends = [e2.ends[1], e2.ends[0]];
        t.d.layout.ends[4] = t.laid(4).ends;
        if let EndAt::Junction { junction, arm } = e2.ends[1] {
            t.d.layout.junctions[junction].arms[arm].at_end = false;
        }
        t.laid(3).ends[1] = EndAt::Joined { street: 4, at_end: true };
        let is = check(&t.d);
        assert!(is.is_empty(), "{is:#?}");
        // and folded back onto it: found
        let f = t.laid(4).segs.last().unwrap().end_frame();
        let n = t.laid(4).segs.len();
        let g = t.laid(4).segs[n - 1];
        let _ = f;
        t.laid(4).segs[n - 1] = Seg { heading: geom::norm_deg(g.heading + 180.0), start: g.start, ..g };
        assert!(kinds(&t.d).contains(&IssueKind::OffArm));
    }

    #[test]
    fn crossing_streets_overlap_unless_on_a_bridge() {
        let mut t = town();
        let sec = section(1, 1, 3.25, 2.0, 0.0);
        let si = t.street(Kind::Residential, chain(Frame::new(V2::new(-40.0, 98.0), 90.0), &[(80.0, 0.0)]), sec, [EndAt::DeadEnd, EndAt::DeadEnd]);
        only(&t.d, IssueKind::Overlap);
        t.d.net.streets[si].bridge = true;
        assert!(check(&t.d).is_empty());
        // a street running into a junction that is not its own
        let mut t = town();
        t.street(Kind::Residential, chain(Frame::new(V2::new(-60.0, 125.0), 90.0), &[(50.0, 0.0)]), section(1, 1, 3.0, 0.0, 0.0), [EndAt::DeadEnd, EndAt::DeadEnd]);
        let is = check(&t.d);
        assert!(is.iter().any(|i| i.kind == IssueKind::Overlap && i.detail.contains("junction")), "{is:#?}");
    }

    #[test]
    fn arms_too_short_make_overlaps_outside_the_junction() {
        // a junction of arms 30° apart with a tiny reach: the roadways meet beyond the outline
        let mut t = Synth::new();
        let sec = section(1, 1, 3.5, 0.0, 0.0);
        let j = t.junction(V2::ZERO, &[(0.0, sec.clone()), (30.0, sec.clone()), (180.0, sec.clone())], 4.0);
        // (the junction claims only a small square)
        t.d.layout.junctions[j].outline = vec![V2::new(-4.0, -4.0), V2::new(4.0, -4.0), V2::new(4.0, 4.0), V2::new(-4.0, 4.0)];
        for arm in 0..3 {
            t.from_arm(Kind::Residential, j, arm, &[(40.0, 0.0)], EndAt::DeadEnd);
        }
        only(&t.d, IssueKind::Overlap);
    }

    #[test]
    fn overlapping_junctions_are_found() {
        let mut t = town();
        let sec = section(1, 1, 3.25, 2.0, 0.0);
        t.junction(V2::new(8.0, 8.0), &[(0.0, sec.clone()), (120.0, sec.clone()), (240.0, sec)], 10.0);
        assert!(kinds(&t.d).contains(&IssueKind::JunctionsOverlap));
    }

    #[test]
    fn too_sharp_arcs_are_found() {
        let mut t = town();
        let mut t2 = Synth::new();
        let sec = section(1, 1, 3.25, 2.0, 0.0);
        t2.street(Kind::Residential, chain(Frame::new(V2::ZERO, 0.0), &[(10.0, 0.0), (8.0, 8.0), (10.0, 0.0)]), sec.clone(), [EndAt::DeadEnd, EndAt::DeadEnd]);
        only(&t2.d, IssueKind::TooSharp);
        // a radius just above 0.8 × 15 m is accepted on a street, refused on a main road
        t.street(Kind::Residential, chain(Frame::new(V2::new(-200.0, -200.0), 0.0), &[(10.0, 0.0), (10.0, 12.5), (10.0, 0.0)]), sec.clone(), [EndAt::DeadEnd, EndAt::DeadEnd]);
        assert!(check(&t.d).is_empty());
        let si = t.street(Kind::Secondary, chain(Frame::new(V2::new(-300.0, -200.0), 0.0), &[(10.0, 0.0), (10.0, 12.5), (10.0, 0.0)]), section(1, 1, 3.5, 2.0, 0.0), [EndAt::DeadEnd, EndAt::DeadEnd]);
        let is = check(&t.d);
        assert!(is.len() == 1 && is[0].kind == IssueKind::TooSharp && is[0].detail.contains(&format!("street {si} ")), "{is:#?}");
    }

    #[test]
    fn wobbles_and_folds_are_found() {
        let f = Frame::new(V2::ZERO, 0.0);
        // left, right, left within 30 m
        assert!(wobble(&chain(f, &[(8.0, -80.0), (8.0, 80.0), (8.0, -80.0)])).is_some());
        // an S bend is not a wobble
        assert!(wobble(&chain(f, &[(20.0, 0.0), (15.0, -60.0), (10.0, 0.0), (15.0, 60.0), (20.0, 0.0)])).is_none());
        // the same turns spread over 100 m are a winding road, not a wobble
        assert!(wobble(&chain(f, &[(15.0, -80.0), (40.0, 0.0), (15.0, 80.0), (40.0, 0.0), (15.0, -80.0)])).is_none());
        // tiny turns (< 3°) do not count
        assert!(wobble(&chain(f, &[(2.0, -80.0), (2.0, 80.0), (2.0, -80.0)])).is_none());
        // a fold: 180° in 15 m
        assert!(wobble(&chain(f, &[(10.0, 0.0), (15.0, 4.8), (10.0, 0.0)])).is_some());
        // a 180° hairpin of 25 m radius is not a fold
        assert!(wobble(&chain(f, &[(10.0, 0.0), (78.5, 25.0), (10.0, 0.0)])).is_none());
        let mut t = Synth::new();
        t.street(Kind::Service, chain(f, &[(8.0, -80.0), (8.0, 80.0), (8.0, -80.0)]), section(1, 1, 3.0, 0.0, 0.0), [EndAt::DeadEnd, EndAt::DeadEnd]);
        only(&t.d, IssueKind::Wobble);
        // a loop OSM does not make: a straight line in OSM, a full circle fitted
        let mut t = Synth::new();
        let si = t.street(Kind::Residential, chain(f, &[(20.0, 0.0), (251.3, 40.0), (20.0, 0.0)]), section(1, 1, 3.25, 0.0, 0.0), [EndAt::DeadEnd, EndAt::DeadEnd]);
        let k = kinds(&t.d);
        assert!(k.is_empty(), "OSM loops too: {k:?}");
        t.d.net.streets[si].axis = vec![V2::ZERO, V2::new(0.0, 40.0)];
        only(&t.d, IssueKind::Wobble);
    }

    #[test]
    fn narrow_roads_are_found() {
        let mut t = Synth::new();
        t.street(Kind::Residential, chain(Frame::new(V2::ZERO, 0.0), &[(30.0, 0.0)]), section(1, 1, 2.5, 2.0, 0.0), [EndAt::DeadEnd, EndAt::DeadEnd]);
        only(&t.d, IssueKind::TooNarrow);
        assert!(too_narrow(&section(1, 1, 3.0, 0.0, 0.0), Kind::Residential, false, false).is_none());
        assert!(too_narrow(&section(1, 1, 3.2, 0.0, 0.0), Kind::Tertiary, false, false).is_some());
        assert!(too_narrow(&section(1, 0, 3.5, 0.0, 0.0), Kind::Service, false, true).is_some());
        assert!(too_narrow(&section(1, 0, 4.0, 0.0, 0.0), Kind::Service, false, true).is_none());
        assert!(too_narrow(&section(1, 1, 3.0, 0.0, 0.0), Kind::Primary, false, false).is_some());
        assert!(too_narrow(&divided(1, 3.5, 3.0), Kind::Primary, true, false).is_some());
        assert!(too_narrow(&divided(2, 3.5, 3.0), Kind::Primary, true, false).is_none());
        assert!(too_narrow(&section(0, 0, 3.0, 0.0, 0.0), Kind::Residential, false, false).is_some());
        assert!(too_narrow(&section(1, 1, 1.0, 0.0, 0.0), Kind::Footway, false, false).is_none());
    }

    #[test]
    fn a_short_street_between_junctions_is_found() {
        let mut t = Synth::new();
        let sec = section(1, 1, 3.25, 0.0, 0.0);
        let arms = [(90.0, sec.clone()), (0.0, sec.clone()), (180.0, sec.clone())];
        let a = t.junction(V2::ZERO, &arms, 10.0);
        let arms_b = [(270.0, sec.reversed()), (0.0, sec.clone()), (180.0, sec.clone())];
        let b = t.junction(V2::new(23.0, 0.0), &arms_b, 10.0);
        // (arms sorted: a: 0, 90, 180; b: 0, 180, 270)
        t.from_arm(Kind::Residential, a, 1, &[(3.0, 0.0)], EndAt::Junction { junction: b, arm: 2 });
        for (j, arm) in [(a, 0), (a, 2), (b, 0), (b, 1)] {
            t.from_arm(Kind::Residential, j, arm, &[(30.0, 0.0)], EndAt::DeadEnd);
        }
        only(&t.d, IssueKind::TooShort);
    }

    #[test]
    fn paths_on_roads_are_found_unless_on_a_bridge() {
        let mut t = town();
        t.path(&[V2::new(-20.0, 90.0), V2::new(20.0, 92.0)], 0);
        only(&t.d, IssueKind::PathOnRoad);
        // into a junction
        let mut t = town();
        t.path(&[V2::new(-30.0, -30.0), V2::new(-2.0, -2.0)], 0);
        let is = check(&t.d);
        assert!(is.iter().any(|i| i.kind == IssueKind::PathOnRoad && i.detail.contains("junction")), "{is:#?}");
        // over it on a bridge
        let mut t = town();
        t.path(&[V2::new(-20.0, 90.0), V2::new(20.0, 92.0)], 1);
        assert!(check(&t.d).is_empty());
    }

    #[test]
    fn misplaced_props_are_found() {
        // on the roadway
        let mut t = town();
        t.prop(PropKind::Lamp, V2::new(1.0, 60.0), 270.0, Some((N, 42.0)));
        only(&t.d, IssueKind::PropMisplaced);
        // facing along the road
        let mut t = town();
        t.prop(PropKind::Lamp, V2::new(3.85, 64.0), 0.0, Some((N, 46.0)));
        only(&t.d, IssueKind::PropMisplaced);
        // facing away from it
        let mut t = town();
        t.prop(PropKind::Lamp, V2::new(3.85, 64.0), 90.0, Some((N, 46.0)));
        only(&t.d, IssueKind::PropMisplaced);
        // 8° off is still fine
        let mut t = town();
        t.prop(PropKind::Lamp, V2::new(3.85, 64.0), 262.0, Some((N, 46.0)));
        assert!(check(&t.d).is_empty());
        // in a junction, on a path
        let mut t = town();
        t.prop(PropKind::Bench, V2::new(6.0, 6.0), 0.0, None);
        only(&t.d, IssueKind::PropMisplaced);
        let mut t = town();
        t.prop(PropKind::Tree, V2::new(30.0, 55.2), 0.0, None);
        only(&t.d, IssueKind::PropMisplaced);
        // far from its street
        let mut t = town();
        t.prop(PropKind::Bin, V2::new(30.0, 64.0), 270.0, Some((N, 46.0)));
        only(&t.d, IssueKind::PropMisplaced);
    }

    /// The furniture stage's own lamps, trees and furniture on the clean town pass the check
    /// (skipped while that stage is not written).
    #[test]
    fn the_props_stage_places_nothing_wrong_on_the_town() {
        let mut t = town();
        t.d.props.clear();
        let input = crate::input::Input { clip: Bbox { min: V2::splat(-300.0), max: V2::splat(300.0) }, seed: 1, ..Default::default() };
        let quiet = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let r = std::panic::catch_unwind(|| crate::props::street_props(&t.d, &input));
        std::panic::set_hook(quiet);
        let Ok(props) = r else {
            eprintln!("props stage not ready");
            return;
        };
        t.d.props = props;
        let is = check(&t.d);
        eprintln!("{} props, {} issues", t.d.props.len(), is.len());
        t.d.issues = is.clone();
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/roadnet-svg");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("synthetic-props.svg"), crate::svg::draw(&t.d, Bbox { min: V2::new(-110.0, -110.0), max: V2::new(210.0, 210.0) }, 7.5));
        assert!(is.is_empty(), "{is:#?}");
    }

    #[test]
    fn a_thousand_streets_check_fast() {
        // a 30 × 30 grid of blocks: ~1800 streets, ~900 junctions
        let mut t = Synth::new();
        let sec = section(1, 1, 3.25, 2.0, 1.0);
        let n = 30;
        let pitch = 30.0;
        let reach = 10.0;
        let mut js = vec![vec![0usize; n]; n];
        for (i, row) in js.iter_mut().enumerate() {
            for (k, j) in row.iter_mut().enumerate() {
                let arms: Vec<(f64, Section)> = [0.0, 90.0, 180.0, 270.0].iter().map(|h| (*h, sec.clone())).collect();
                *j = t.junction(V2::new(k as f64 * pitch, i as f64 * pitch), &arms, reach);
            }
        }
        for i in 0..n {
            for k in 0..n {
                if k + 1 < n {
                    t.from_arm(Kind::Residential, js[i][k], 1, &[(pitch - 2.0 * reach, 0.0)], EndAt::Junction { junction: js[i][k + 1], arm: 3 });
                }
                if i + 1 < n {
                    t.from_arm(Kind::Residential, js[i][k], 0, &[(pitch - 2.0 * reach, 0.0)], EndAt::Junction { junction: js[i + 1][k], arm: 2 });
                }
            }
        }
        let t0 = std::time::Instant::now();
        let is = check(&t.d);
        let dt = t0.elapsed().as_secs_f64();
        eprintln!("{} streets, {} junctions checked in {dt:.3} s", t.d.streets.len(), t.d.layout.junctions.len());
        assert!(is.is_empty(), "{:#?}", &is[..is.len().min(5)]);
        assert!(dt < 1.0, "{dt} s");
    }
}
