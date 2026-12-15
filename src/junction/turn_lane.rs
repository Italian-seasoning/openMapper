//! Turning lanes before openMapper's junctions, and medians that end there as kerbed islands.
//!
//! An arm given a left-turn lane (a right-turn lane where traffic keeps left) is cut back by the
//! lane's taper and storage, and the plate reaches out along it to where its road now ends: the
//! last stretch of the road becomes the plate's own approach, laid from the road type's own
//! profiles as the road would have run on straight, only wider. Seen coming in, the lanes coming
//! in keep their place; the half beyond them (the lanes going out, their kerb and footway) moves
//! away over the taper along a reverse curve, as German practice widens a road towards its middle
//! for a turning lane, and in the room that opens the turning lane appears, in the road's own
//! asphalt. A road with a raised median takes the lane out of the median instead (the far half
//! moving only as far as the median is too narrow for it), and what is left of the median ends at
//! the mouth with a rounded, kerbed nose; a median can also end there as an island without a lane.
//!
//! The approach's paths are the road's lanes and footways run on to the mouth, the turning lane's
//! branching off the lane coming in next to the middle halfway along the taper. At the mouth the
//! turning lane is a lane coming in of its own: by itself it leads only the way it turns, and the
//! lanes beside it lose that turn (the lane connector may choose otherwise). Its markings: a
//! hatched wedge where the lane begins to open, a broad broken line where traffic moves over into
//! it, a solid line beside it along the storage, and arrows. What is asked is kept in the options
//! line of the junction's `.sco` (`turns=`) by the arm's heading, so a junction made again when a
//! road moves lays it again; the road is cut back when a lane is asked for and carried on again
//! when it is given up ([`fit_roads`]).

use std::sync::Arc;

use omsi_map::MapSpline;

use super::*;
use crate::i18n::tr;

/// A turning lane (or a median's island) asked for on an arm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnLane {
    /// The arm, by its heading out of the junction on the map (degrees).
    pub out: f64,
    /// The taper the road widens over and the length of the lane at its full width (m); both 0:
    /// no lane, the median only ending as an island before the junction.
    pub taper: f64,
    pub storage: f64,
}

/// The lengths a new turning lane gets (m), as in towns, and the lengths it may have.
pub const DEFAULT_TAPER: f64 = 30.0;
pub const DEFAULT_STORAGE: f64 = 30.0;
pub const TAPERS: std::ops::RangeInclusive<f64> = 10.0..=100.0;
pub const STORAGES: std::ops::RangeInclusive<f64> = 5.0..=150.0;
/// How far a median ending as an island without a lane runs on into the plate (m).
const ISLAND_ROOM: f64 = 3.0;
/// The nose of an island is rounded with half its width, at most this radius at its corners (m).
const NOSE_RADIUS: f64 = 2.0;
/// The narrowest island a median is left as beside a turning lane (m).
const NARROWEST_ISLAND: f64 = 0.5;
/// The turning lane is as wide as the lane it branches off, within these (m).
const LANE_WIDTHS: (f64, f64) = (2.75, 3.75);
/// The arrows painted in the turning lane and beside it (m).
const ARROW: f64 = 5.0;
/// The lane's markings: a lane line, the broad broken line over the taper (dash and gap) and the
/// hatching's stripes, every so far (m).
const LINE_W: f64 = 0.15;
const BROAD_W: f64 = 0.3;
const BROAD_DASH: (f64, f64) = (3.0, 1.5);
const HATCH_W: f64 = 0.25;
const HATCH_STEP: f64 = 2.0;

impl TurnLane {
    /// A turning lane of the usual lengths on the arm running out along `out`.
    pub fn lane(out: f64) -> TurnLane {
        TurnLane { out, taper: DEFAULT_TAPER, storage: DEFAULT_STORAGE }
    }

    /// A median ending as an island, no lane.
    pub fn island(out: f64) -> TurnLane {
        TurnLane { out, taper: 0.0, storage: 0.0 }
    }

    pub fn has_lane(&self) -> bool {
        self.taper > 0.0
    }

    /// How far before the junction the road ends for it (m): the plate's approach.
    pub fn length(&self) -> f64 {
        if self.has_lane() { self.taper + self.storage } else { ISLAND_ROOM }
    }

    fn clamped(self) -> TurnLane {
        if !self.has_lane() {
            return TurnLane::island(self.out);
        }
        TurnLane { taper: self.taper.clamp(*TAPERS.start(), *TAPERS.end()), storage: self.storage.clamp(*STORAGES.start(), *STORAGES.end()), ..self }
    }
}

/// The options line's words for these: ` turns=90.0/30/30,270.0/0/0`.
pub(super) fn words(turns: &[TurnLane]) -> String {
    let v: Vec<String> = turns.iter().map(|t| format!("{:.1}/{:.0}/{:.0}", t.out, t.taper, t.storage)).collect();
    format!(" turns={}", v.join(","))
}

/// The turning lanes an options line names (`turns=`).
pub(super) fn read(v: &str) -> Vec<TurnLane> {
    v.split(',')
        .filter_map(|w| {
            let mut p = w.split('/');
            let out = p.next()?.parse().ok()?;
            let taper = p.next()?.parse().ok()?;
            let storage = p.next()?.parse().ok()?;
            Some(TurnLane { out, taper, storage }.clamped())
        })
        .collect()
}

/// The one of `turns` asked for on the arm running out along `out` (within the match of an arm
/// found again by its heading).
pub(super) fn asked(turns: &[TurnLane], out: f64) -> Option<TurnLane> {
    let outs: Vec<f64> = turns.iter().map(|t| t.out).collect();
    lanes_conn::arm_along(&outs, out).map(|i| turns[i])
}

/// How an arm's road lies across for a turning lane, seen coming in: `x` is measured across from
/// the road's line towards the lanes coming in.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Layout {
    /// From the road type's x (as its file has it) to x across: `across` times it.
    across: f64,
    /// +1 where the lanes coming in lie right of the way in (traffic keeps right), -1 left.
    sigma: f64,
    /// The raised median's edges; where there is none, both the line the far half parts from.
    x_a: f64,
    x_b: f64,
    /// The turning lane's width (0: none) and how far the far half moves away for it.
    width: f64,
    shift: f64,
    /// The radius of the nose where the median ends as an island.
    nose: Option<f64>,
    /// The lane coming in next to the middle, which the turning lane branches off.
    inner: f64,
    road_z: f64,
}

impl Layout {
    /// The blinker of the turn the lane is for: left where traffic keeps right.
    fn blinker(&self) -> i32 {
        if self.sigma > 0.0 { 2 } else { 3 }
    }

    /// The middle of the turning lane.
    fn lane_x(&self) -> f64 {
        self.x_b - self.width * 0.5
    }

    /// Whether a part of the road lying across at `mid` keeps its place (the lanes coming in and
    /// what lies beyond them), rather than moving with the median or the far half.
    fn kept(&self, mid: f64) -> bool {
        mid > self.x_b + 0.01
    }

    /// Whether it is the median's.
    fn in_median(&self, mid: f64) -> bool {
        !self.kept(mid) && self.x_b - self.x_a > 1e-6 && mid >= self.x_a - 0.01
    }
}

/// How the road of type `model` lies across for a turning lane (`lane`; else for its median to
/// end as an island), the arm being its end (`at_end`) or its start, its roadway at `road_z`;
/// `paint` its lines. Or why it cannot have one.
pub(super) fn layout(model: &SplineModel, mirror: bool, at_end: bool, road_z: f64, paint: Option<&RoadPaint>, lane: bool) -> Result<Layout, &'static str> {
    let m = if mirror { -1.0 } else { 1.0 };
    let vdir = if at_end { m } else { -m };
    if model.def.paths.iter().any(|p| p.kind == 2) {
        return Err(tr("A road with tracks gets no turning lane or island here", "Дороге с рельсами здесь не делается полоса поворота или островок"));
    }
    // (right of the way in: the spline's x runs that way where its end is at the junction)
    let (mut ins, mut outs) = (Vec::new(), Vec::new());
    for p in model.def.paths.iter().filter(|p| p.kind == 0) {
        let x = vdir * p.start[0] as f64;
        match p.direction {
            0 if at_end => ins.push(x),
            1 if !at_end => ins.push(x),
            0 | 1 => outs.push(x),
            _ => {}
        }
    }
    if ins.is_empty() || outs.is_empty() {
        return Err(tr("Only a road with traffic both ways gets a turning lane", "Полоса поворота делается только на дороге с движением в обе стороны"));
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let sigma = if mean(&ins) > mean(&outs) { 1.0 } else { -1.0 };
    let across = sigma * vdir;
    let inner = ins.iter().map(|x| x * sigma).fold(f64::MAX, f64::min);
    let outer = outs.iter().map(|x| x * sigma).fold(f64::MIN, f64::max);
    if inner <= outer + 1.0 {
        return Err(tr("The road's lanes each way do not lie side by side", "Полосы дороги в разные стороны не лежат рядом"));
    }
    // a raised median between the lanes each way: its edges
    let raised: Vec<f64> = model
        .def
        .profiles
        .iter()
        .flat_map(|p| p.points.iter())
        .filter(|q| q.z as f64 > road_z + 0.05)
        .map(|q| across * q.x as f64)
        .filter(|x| *x > outer + 0.3 && *x < inner - 0.3)
        .collect();
    let (x_a, x_b, island) = if raised.is_empty() {
        // (none: the far half parts from the lanes coming in at the line down the middle,
        // which goes with it)
        let c = (inner + outer) * 0.5;
        let edge = paint.into_iter().flat_map(|p| p.lines.iter()).map(|l| (across * l.x, l.width)).filter(|(x, _)| (x - c).abs() <= 0.6).map(|(x, w)| x + w * 0.5 + 0.005).fold(f64::MIN, f64::max);
        let x = if edge > f64::MIN { edge.min(inner - 1.0) } else { c };
        (x, x, false)
    } else {
        (raised.iter().cloned().fold(f64::MAX, f64::min), raised.iter().cloned().fold(f64::MIN, f64::max), true)
    };
    if !lane && !island {
        return Err(tr("This road has no raised median to end as an island", "У этой дороги нет приподнятой разделительной полосы, которая могла бы кончиться островком"));
    }
    let width = if lane { (2.0 * (inner - x_b)).clamp(LANE_WIDTHS.0, LANE_WIDTHS.1) } else { 0.0 };
    // (a median gives up its width first, down to a narrow island; the far half the rest)
    let shift = if island { (width + NARROWEST_ISLAND - (x_b - x_a)).max(0.0) } else { width };
    let nose = island.then(|| ((x_b - x_a + shift - width) * 0.5).min(NOSE_RADIUS));
    Ok(Layout { across, sigma, x_a, x_b, width, shift, nose, inner, road_z })
}

/// A profile point across: (x, height, u, v per metre).
type Pt = (f64, f64, f64, f64);

/// An arm's approach: the stretch between its road's end and its mouth, part of the plate.
#[derive(Clone)]
pub(super) struct Approach {
    /// The arm (its place in the plate's order).
    pub arm: usize,
    lay: Layout,
    model: Arc<SplineModel>,
    /// The road's spline ends at the junction (else it starts there).
    at_end: bool,
    /// Where the road ends (its line, in the plate's frame: its helper goes there), the heading
    /// out there, and where the mouth lies, `length` m in.
    pub end: DVec3,
    out: f64,
    mouth: DVec3,
    pub length: f64,
    taper: f64,
    /// The road's textures run on into it: v = v per metre · (`vbase` + `vdir` · m in from the end).
    vbase: f64,
    vdir: f64,
    /// The roadway's own asphalt (see `ArmGeo::road_tex`), and its edges across.
    road_tex: Option<(PathBuf, f64, f64, f64, f64, f64)>,
    edges: (f64, f64),
}

impl Approach {
    /// How far the part of the road `amp` m across from its place has moved, `s` m in from the
    /// road's end: along the reverse curve of the taper, two arcs alike.
    fn curve(&self, s: f64, amp: f64) -> f64 {
        let t = self.taper;
        if amp.abs() < 1e-9 || s <= 0.0 {
            return 0.0;
        }
        if s >= t {
            return amp;
        }
        let r = (t * t + amp * amp) / (4.0 * amp);
        let bow = |d: f64| r - (r * r - d * d).max(0.0).sqrt();
        if s <= t * 0.5 { bow(s) } else { amp - bow(t - s) }
    }

    /// Where a point `x` across lies at `s` m in: kept, else with the median or the far half.
    fn at(&self, x: f64, s: f64, kept: bool) -> f64 {
        let l = &self.lay;
        if kept {
            return x;
        }
        let (k, f) = (self.curve(s, l.width), self.curve(s, l.shift));
        if x <= l.x_a || l.x_b - l.x_a < 1e-6 {
            return x - f;
        }
        let t = ((x - l.x_a) / (l.x_b - l.x_a)).clamp(0.0, 1.0);
        let (a, b) = (l.x_a - f, l.x_b - k);
        a + (b - a) * t
    }

    /// The point `x` across, `h` over the road's line, `s` m in from its end (the plate's frame).
    fn place(&self, s: f64, x: f64, h: f64) -> DVec3 {
        let p = self.flat(s, x);
        DVec3::new(p.x, p.y, self.line_z(s) + h)
    }

    fn flat(&self, s: f64, x: f64) -> DVec2 {
        let (din, rin) = (-roads::dir(self.out), -roads::right(self.out));
        self.end.truncate() + din * s + rin * (self.lay.sigma * x)
    }

    /// The road's line's height `s` m in: evenly from its end to the mouth.
    fn line_z(&self, s: f64) -> f64 {
        self.end.z + (self.mouth.z - self.end.z) * (s / self.length).clamp(0.0, 1.0)
    }

    fn v(&self, per_m: f64, s: f64) -> f64 {
        per_m * (self.vbase + self.vdir * s)
    }

    /// Where the island's nose begins, if the median ends as one.
    fn nose_from(&self) -> Option<(f64, f64)> {
        self.lay.nose.map(|r| ((self.length - r).max(self.taper), r))
    }

    /// The places along it the mesh is laid at: every metre or so over the taper, and where the
    /// nose begins.
    fn stations(&self) -> Vec<f64> {
        let mut v = Vec::new();
        if self.taper > 0.0 {
            let n = self.taper.ceil().max(4.0) as usize;
            v.extend((0..n).map(|i| self.taper * i as f64 / n as f64));
        } else {
            v.push(0.0);
        }
        v.push(self.taper);
        if let Some((s, _)) = self.nose_from() {
            v.push(s);
        }
        v.push(self.length);
        v.sort_by(f64::total_cmp);
        v.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        v
    }

    /// A profile's piece from `a` to `b` cut at the median's edges, so each part lies wholly in
    /// the far half, the median or the part kept.
    fn cut(&self, a: Pt, b: Pt) -> Vec<(Pt, Pt)> {
        let (lo, hi) = (a.0.min(b.0), a.0.max(b.0));
        let mut xs: Vec<f64> = [self.lay.x_a, self.lay.x_b].into_iter().filter(|x| *x > lo + 1e-4 && *x < hi - 1e-4).collect();
        xs.dedup_by(|p, q| (*p - *q).abs() < 1e-6);
        if a.0 > b.0 {
            xs.reverse();
        }
        let mut pts = vec![a];
        for x in xs {
            let t = (x - a.0) / (b.0 - a.0);
            pts.push((x, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t, a.3 + (b.3 - a.3) * t));
        }
        pts.push(b);
        pts.windows(2).map(|w| (w[0], w[1])).collect()
    }
}

/// The approaches of the arms `turns` asks for, laid on `plate` (its frame's centre `centre`):
/// each such arm's mouth moved in from its road's end, its far half widened, its lanes moved with
/// it and the turning lane added as a lane coming in. Also the turning lanes as the arms now run
/// (by their heading), those of arms no longer there left out; one that cannot be laid any more
/// (its road changed) is kept, its arm left as it is.
pub(super) fn approaches(doc: &Document, assets: &mut Assets, arms: &[Arm], plate: &mut PlateFrame, centre: DVec3, turns: &[TurnLane]) -> (Vec<Approach>, Vec<TurnLane>) {
    let (mut out, mut kept) = (Vec::new(), Vec::new());
    if turns.is_empty() {
        return (out, kept);
    }
    let outs: Vec<f64> = plate.arms.iter().map(|g| roads::norm_deg(g.out + plate.turn)).collect();
    let mut taken: Vec<usize> = Vec::new();
    for t in turns {
        let Some(n) = lanes_conn::arm_along(&outs, t.out).filter(|n| !taken.contains(n)) else { continue };
        taken.push(n);
        kept.push(TurnLane { out: outs[n], ..*t });
        let Some(a) = plate.order.get(n).and_then(|i| arms.get(*i)) else { continue };
        let Some(s) = doc.spline(a.key, a.id) else { continue };
        let Some(model) = assets.spline(&s.file) else { continue };
        let g = plate.arms[n].clone();
        let paint = road_paint(&model);
        let Ok(lay) = layout(&model, s.mirror, a.at_end, g.road_z, Some(&paint), t.has_lane()) else { continue };
        let length = t.length();
        let far = (g.end - centre).truncate().length();
        if far < length + 3.0 {
            continue;
        }
        let in2 = g.end.truncate() - roads::dir(g.out) * length;
        let mouth = DVec3::new(in2.x, in2.y, g.end.z + (centre.z - g.end.z) * length / far);
        let m = if s.mirror { -1.0 } else { 1.0 };
        // (the roadway's edges, right of the way out, across)
        let e = (lay.sigma * g.left_w, -lay.sigma * g.right_w);
        let ap = Approach {
            arm: n,
            lay,
            model: model.clone(),
            at_end: a.at_end,
            end: g.end,
            out: g.out,
            mouth,
            length,
            taper: if t.has_lane() { t.taper } else { 0.0 },
            vbase: ((if a.at_end { s.length } else { 0.0 }) + s.tex_offset) * m,
            vdir: g.vdir,
            road_tex: g.road_tex.clone(),
            edges: (e.0.min(e.1), e.0.max(e.1)),
        };
        widen(plate, &ap);
        out.push(ap);
    }
    (out, kept)
}

/// The plate's arm as it is at the approach's mouth: there, wider by the far half's move, its
/// lanes moved with it and the turning lane one more lane coming in.
fn widen(plate: &mut PlateFrame, a: &Approach) {
    let (lay, n, len) = (&a.lay, a.arm, a.length);
    let (din, rin) = (-roads::dir(a.out), -roads::right(a.out));
    let up = a.mouth.z - a.end.z;
    {
        let g = &mut plate.arms[n];
        g.end = a.mouth;
        // (the far half lies right of the way out where the lanes coming in lie right of the way in)
        if lay.sigma > 0.0 {
            g.right_w += lay.shift;
        } else {
            g.left_w += lay.shift;
        }
    }
    let inner = plate.lanes.iter().filter(|l| l.arm == n && l.kind == 0 && l.incoming).min_by(|p, q| (lay.sigma * p.side).total_cmp(&(lay.sigma * q.side))).copied();
    for l in plate.lanes.iter_mut().filter(|l| l.arm == n) {
        let x = lay.sigma * l.side;
        let to = a.at(x, len, lay.kept(x));
        let p = l.pos.truncate() + din * len + rin * (lay.sigma * (to - x));
        l.pos = DVec3::new(p.x, p.y, l.pos.z + up);
        l.side = lay.sigma * to;
    }
    if lay.width > 0.0 {
        let h = inner.map(|l| l.pos.z - a.end.z).unwrap_or(lay.road_z);
        let p = a.mouth.truncate() + rin * (lay.sigma * lay.lane_x());
        plate.lanes.push(LaneEnd { arm: n, pos: DVec3::new(p.x, p.y, a.mouth.z + h), flow: roads::norm_deg(a.out + 180.0), kind: 0, width: lay.width * 0.9, side: lay.sigma * lay.lane_x(), incoming: true, turn: Some(lay.blinker()) });
    }
}

/// The ways through as lanes counted from the right (arm in, lane in, arm out, lane out).
pub(super) fn way_ids(lanes: &[LaneEnd], ways: &[(&LaneEnd, &LaneEnd, i32, usize)]) -> Vec<lanes_conn::Way> {
    ways.iter()
        .filter_map(|(a, b, _, i)| {
            let k = lanes_conn::lanes_of(lanes, *i, true).iter().position(|x| std::ptr::eq(*x, *a))?;
            let l = lanes_conn::lanes_of(lanes, b.arm, false).iter().position(|x| std::ptr::eq(*x, *b))?;
            Some((*i, k, b.arm, l))
        })
        .collect()
}

/// The junction's own ways, kept to what a turning lane is for: from the turning lane only the
/// way it turns, and that way from it alone (where it has such a way at all).
pub(super) fn keep_turns(ways: &mut Vec<(&LaneEnd, &LaneEnd, i32, usize)>) {
    let mut turning: Vec<(usize, i32)> = ways.iter().filter_map(|w| w.0.turn.map(|b| (w.3, b))).collect();
    turning.dedup();
    for (arm, b) in turning {
        if !ways.iter().any(|w| w.3 == arm && w.0.turn == Some(b) && w.2 == b) {
            continue;
        }
        ways.retain(|w| w.3 != arm || (w.0.turn == Some(b)) == (w.2 == b));
    }
}

/// The arm's painted lines as they are at the mouth: those of the far half moved with it, and the
/// line between the turning lane and the lanes beside it.
pub(super) fn widen_paint(p: &mut Option<ArmPaint>, a: &Approach) {
    let Some(p) = p else { return };
    let lay = &a.lay;
    for l in &mut p.lines {
        // (right of the way out, as the plate has them: across the other way round)
        let x = -lay.sigma * l.0;
        l.0 = -lay.sigma * a.at(x, a.length, lay.kept(x));
    }
    if lay.width > 0.0 {
        p.lines.push((-lay.sigma * lay.x_b, LINE_W, true));
    }
}

/// A straight or the reverse curve (two arcs alike) from `x0` across at `s0` to `x1` at `s1`.
fn run(a: &Approach, s0: f64, x0: f64, s1: f64, x1: f64) -> Vec<Seg> {
    let (p, q) = (a.flat(s0, x0), a.flat(s1, x1));
    if (x1 - x0).abs() < 1e-3 {
        return roads::straight(p, q).into_iter().collect();
    }
    let h = roads::norm_deg(a.out + 180.0);
    let mid = (p + q) * 0.5;
    let Some(first) = roads::arc_to_any(p, h, mid) else { return roads::straight(p, q).into_iter().collect() };
    match roads::arc_to_any(mid, first.end_heading(), q) {
        Some(second) => vec![first, second],
        None => roads::straight(p, q).into_iter().collect(),
    }
}

/// The approach's `[path]`s: the road's lanes and footways run on from its end to the mouth (those
/// that move over the taper's reverse curve), and the turning lane, branching off the lane coming
/// in next to the middle halfway along the taper. A lane coming in is its arm's (for the right of
/// way); the turning lane blinks the way it turns.
pub(super) fn paths(a: &Approach) -> Vec<PathRec> {
    let lay = &a.lay;
    let mut out = Vec::new();
    let branch = a.taper * 0.5;
    // (along `pieces`, from the road's end in: their heights on the road's line, `h` over it)
    let mut push = |segs: Vec<(Seg, f64, f64)>, h: f64, kind: i32, width: f64, incoming: Option<bool>, blinker: i32| {
        let from = (kind == 0 && incoming == Some(true)).then_some(a.arm);
        let mut recs: Vec<PathRec> = segs.into_iter().map(|(seg, s0, s1)| PathRec { seg, z0: a.line_z(s0) + h, z1: a.line_z(s1) + h, kind, width, direction: if incoming.is_none() { 2 } else { 0 }, blinker, light: None, from }).collect();
        if incoming == Some(false) {
            // (the lanes going out run from the mouth to the road)
            recs = recs.into_iter().rev().map(|r| PathRec { seg: roads::reverse(&r.seg), z0: r.z1, z1: r.z0, ..r }).collect();
        }
        out.extend(recs);
    };
    let pieces = |s0: f64, x0: f64, s1: f64, x1: f64| -> Vec<(Seg, f64, f64)> {
        let segs = run(a, s0, x0, s1, x1);
        let total: f64 = segs.iter().map(|g| g.length).sum::<f64>().max(1e-9);
        let mut acc = 0.0;
        segs.into_iter()
            .map(|g| {
                let r = (g, s0 + (s1 - s0) * acc / total, s0 + (s1 - s0) * (acc + g.length) / total);
                acc += g.length;
                r
            })
            .collect()
    };
    let mut inner_h = lay.road_z;
    for p in a.model.def.paths.iter().filter(|p| p.kind == 0 || p.kind == 1) {
        let x = lay.across * p.start[0] as f64;
        let h = p.start[2] as f64;
        // (along the spline is the way in where its end is at the junction)
        let incoming = match p.direction {
            0 => Some(a.at_end),
            1 => Some(!a.at_end),
            _ => None,
        };
        let kept = lay.kept(x);
        let x1 = a.at(x, a.length, kept);
        let mut segs = Vec::new();
        if kept || a.taper <= 0.0 || (x1 - x).abs() < 1e-3 {
            if p.kind == 0 && incoming == Some(true) && lay.width > 0.0 && (x - lay.inner).abs() < 1e-6 {
                // (the lane the turning lane branches off: its path ends where it does)
                segs.extend(pieces(0.0, x, branch, x));
                segs.extend(pieces(branch, x, a.length, x));
                inner_h = h;
            } else {
                segs.extend(pieces(0.0, x, a.length, x));
            }
        } else {
            segs.extend(pieces(0.0, x, a.taper, x1));
            segs.extend(pieces(a.taper, x1, a.length, x1));
        }
        push(segs, h, p.kind, p.width as f64, incoming, 0);
    }
    if lay.width > 0.0 {
        let mut segs = pieces(branch, lay.inner, a.taper, lay.lane_x());
        segs.extend(pieces(a.taper, lay.lane_x(), a.length, lay.lane_x()));
        push(segs, inner_h, 0, lay.width * 0.9, Some(true), lay.blinker());
    }
    out
}

/// The approach's mesh: the road type's profiles laid along it, each part kept, moved with the
/// median or with the far half; the turning lane's asphalt in the room that opens; the island's
/// nose. Its roadway goes into the plate's (where paint is laid). `period` and `along`: the
/// plate's own asphalt (its first material), for a road without a texture of its own.
pub(super) fn add_mesh(mesh: &mut Mesh, a: &Approach, period: f64, along: f64) {
    let lay = &a.lay;
    let st = a.stations();
    let lat = -roads::right(a.out) * lay.sigma;
    let nose = a.nose_from();
    let quad = |mesh: &mut Mesh, p: [DVec3; 4], uv: [[f64; 2]; 4], mat: usize, road: bool| {
        // (the face's normal across: up for a flat part, sideways for a kerb's face)
        let d = p[1] - p[0];
        let across = d.truncate().dot(lat);
        let mut n = DVec3::new(lat.x * -d.z, lat.y * -d.z, across);
        if n.length() < 1e-9 {
            n = DVec3::Z;
        }
        if n.z < -1e-9 {
            n = -n;
        }
        mesh.tri([p[0], p[1], p[2]], [uv[0], uv[1], uv[2]], n, mat);
        mesh.tri([p[1], p[3], p[2]], [uv[1], uv[3], uv[2]], n, mat);
        if road {
            mesh.roadway.push([p[0], p[1], p[2]]);
            mesh.roadway.push([p[1], p[3], p[2]]);
        }
    };
    // the road's own profiles
    for prof in a.model.def.profiles.iter().filter(|p| p.points.len() >= 2) {
        let mat = mesh.material(a.model.materials.get(prof.texture).and_then(|m| m.texture.clone()));
        for w in prof.points.windows(2) {
            let pt = |q: &omsi_scenery::SplineProfilePoint| -> Pt { (lay.across * q.x as f64, q.z as f64, q.u as f64, q.v_scale as f64) };
            for (p, q) in a.cut(pt(&w[0]), pt(&w[1])) {
                let mid = (p.0 + q.0) * 0.5;
                let kept = lay.kept(mid);
                let median = lay.in_median(mid);
                // (the median stops where its nose begins; the roadway is where the lanes run)
                let last = match nose {
                    Some((s, _)) if median => s,
                    _ => a.length,
                };
                let flat = (p.1 - lay.road_z).abs() < 0.06 && (q.1 - lay.road_z).abs() < 0.06;
                let road = flat && !median && p.0.min(q.0) >= a.edges.0 - 0.05 && p.0.max(q.0) <= a.edges.1 + 0.05;
                for s in st.windows(2).filter(|s| s[1] <= last + 1e-6) {
                    let (s0, s1) = (s[0], s[1]);
                    let pts = [a.place(s0, a.at(p.0, s0, kept), p.1), a.place(s0, a.at(q.0, s0, kept), q.1), a.place(s1, a.at(p.0, s1, kept), p.1), a.place(s1, a.at(q.0, s1, kept), q.1)];
                    let uv = [[p.2, a.v(p.3, s0)], [q.2, a.v(q.3, s0)], [p.2, a.v(p.3, s1)], [q.2, a.v(q.3, s1)]];
                    quad(mesh, pts, uv, mat, road);
                }
            }
        }
    }
    // the asphalt that opens: the road's own, from the middle of a lane, in bands of at most
    // 0.6 of a lane mirrored to and fro (as a bus bay's), else the plate's
    let asphalt = |mesh: &mut Mesh, s0: f64, s1: f64, xs0: (f64, f64), xs1: (f64, f64), whole: f64| {
        let z = lay.road_z;
        match &a.road_tex {
            Some((tex, u_c, range, per_m, width, lane)) => {
                let mat = mesh.material(Some(tex.clone()));
                let du = range / width.max(0.1);
                let bands = (whole / (0.6 * lane.max(1.0))).ceil().max(1.0) as usize;
                let half_u = (whole / bands as f64 * du).abs() * 0.5;
                let vs = 1.0 / per_m.max(0.1);
                for k in 0..bands {
                    let (f0, f1) = (k as f64 / bands as f64, (k + 1) as f64 / bands as f64);
                    let x = |e: (f64, f64), f: f64| e.0 + (e.1 - e.0) * f;
                    let (ua, ub) = if k % 2 == 0 { (u_c - half_u, u_c + half_u) } else { (u_c + half_u, u_c - half_u) };
                    let pts = [a.place(s0, x(xs0, f0), z), a.place(s0, x(xs0, f1), z), a.place(s1, x(xs1, f0), z), a.place(s1, x(xs1, f1), z)];
                    quad(mesh, pts, [[ua, a.v(vs, s0)], [ub, a.v(vs, s0)], [ua, a.v(vs, s1)], [ub, a.v(vs, s1)]], mat, true);
                }
            }
            None => {
                let (fwd, side) = (roads::dir(along), roads::right(along));
                let uv = |p: DVec3| [(p.x * side.x + p.y * side.y) / period, -(p.x * fwd.x + p.y * fwd.y) / period];
                let pts = [a.place(s0, xs0.0, z), a.place(s0, xs0.1, z), a.place(s1, xs1.0, z), a.place(s1, xs1.1, z)];
                quad(mesh, pts, pts.map(uv), 0, true);
            }
        }
    };
    if lay.width > 0.0 {
        for s in st.windows(2) {
            let (s0, s1) = (s[0], s[1]);
            if a.curve(s1, lay.width) < 1e-3 {
                continue;
            }
            let edge = |s: f64| (a.at(lay.x_b, s, false), lay.x_b);
            asphalt(mesh, s0, s1, edge(s0), edge(s1), lay.width);
        }
    }
    // the island's nose: the median's top rounded off with its kerb round it, the roadway's
    // asphalt beside it
    if let Some((from, r)) = nose {
        let (ml, mr) = (a.at(lay.x_a, a.length, false), a.at(lay.x_b, a.length, false));
        asphalt(mesh, from, a.length, (ml, mr), (ml, mr), mr - ml);
        island(mesh, a, from, r, ml, mr);
    }
}

/// The nose of the median's island from `from` (m in) to the mouth, `r` its corners' radius,
/// between `ml` and `mr` across: its top as the median's, its kerb's face round it.
fn island(mesh: &mut Mesh, a: &Approach, from: f64, r: f64, ml: f64, mr: f64) {
    let lay = &a.lay;
    // (the median's parts: its top, the highest flat part, and its kerb's face)
    let mut top: Option<(usize, Pt, Pt)> = None;
    let mut face: Option<(usize, Pt, Pt)> = None;
    for prof in a.model.def.profiles.iter() {
        for w in prof.points.windows(2) {
            let pt = |q: &omsi_scenery::SplineProfilePoint| -> Pt { (lay.across * q.x as f64, q.z as f64, q.u as f64, q.v_scale as f64) };
            let (p, q) = (pt(&w[0]), pt(&w[1]));
            if !lay.in_median((p.0 + q.0) * 0.5) {
                continue;
            }
            if (p.0 - q.0).abs() < 0.02 && (p.1 - q.1).abs() > 0.05 {
                face.get_or_insert((prof.texture, p, q));
            } else if (p.1 - q.1).abs() < 0.03 && p.1 > lay.road_z + 0.05 && top.as_ref().is_none_or(|t| p.1 > t.1 .1 + 0.01 || (q.0 - p.0).abs() > (t.2 .0 - t.1 .0).abs()) {
                top = Some((prof.texture, p, q));
            }
        }
    }
    let Some((tex, p, q)) = top else { return };
    let ht = p.1.max(q.1);
    let tex_of = |i: usize| a.model.materials.get(i).and_then(|m| m.texture.clone());
    let mat = mesh.material(tex_of(tex));
    let u_at = |x: f64| if (q.0 - p.0).abs() > 1e-6 { p.2 + (q.2 - p.2) * (x - p.0) / (q.0 - p.0) } else { p.2 };
    // the outline from the left edge round to the right one (s in, x across)
    let mut outline: Vec<(f64, f64)> = Vec::new();
    let steps = 6;
    for i in 0..=steps {
        let t = std::f64::consts::FRAC_PI_2 * i as f64 / steps as f64;
        outline.push((from + r * t.sin(), ml + r - r * t.cos()));
    }
    for i in 0..=steps {
        let t = std::f64::consts::FRAC_PI_2 * i as f64 / steps as f64;
        outline.push((from + r * t.cos(), mr - r + r * t.sin()));
    }
    let centre = (from, (ml + mr) * 0.5);
    let top_pt = |c: (f64, f64)| a.place(c.0, c.1, ht);
    let uv = |c: (f64, f64)| [u_at(c.1), a.v(p.3, c.0)];
    for w in outline.windows(2) {
        mesh.tri([top_pt(centre), top_pt(w[0]), top_pt(w[1])], [uv(centre), uv(w[0]), uv(w[1])], DVec3::Z, mat);
    }
    // its kerb's face, from the roadway up to the top
    let (fmat, u_low, u_high, vs) = match face {
        Some((t, f0, f1)) => {
            let (lo, hi) = if f0.1 < f1.1 { (f0, f1) } else { (f1, f0) };
            (mesh.material(tex_of(t)), lo.2, hi.2, hi.3)
        }
        None => (mat, u_at(ml), u_at(ml), p.3),
    };
    let mut run = a.v(vs, from);
    let mid = a.flat(centre.0, centre.1);
    for w in outline.windows(2) {
        let (c0, c1) = (w[0], w[1]);
        let len = (a.flat(c1.0, c1.1) - a.flat(c0.0, c0.1)).length();
        let (b0, b1) = (a.place(c0.0, c0.1, lay.road_z), a.place(c1.0, c1.1, lay.road_z));
        let (t0, t1) = (a.place(c0.0, c0.1, ht), a.place(c1.0, c1.1, ht));
        let out = ((b0 + b1) * 0.5).truncate() - mid;
        let n = DVec3::new(out.x, out.y, 0.0);
        let v1 = run + vs * len;
        mesh.tri([b0, b1, t0], [[u_low, run], [u_low, v1], [u_high, run]], n, fmat);
        mesh.tri([b1, t1, t0], [[u_low, v1], [u_high, v1], [u_high, run]], n, fmat);
        run = v1;
    }
}

/// The turning lane's markings, in the road's paint (`rgb`, white where it has none): a hatched
/// wedge over the first half of the taper, bordered along the lanes coming in; a broad broken
/// line over its second half, where traffic moves over into the lane; a solid line beside it
/// along the storage; and arrows on the lanes coming in for the ways they lead (`ways`).
pub(super) fn add_marks(mesh: &mut Mesh, a: &Approach, lanes: &[LaneEnd], ways: &[lanes_conn::Way], rgb: Option<[u8; 3]>, tex_dir: &Path) {
    let lay = &a.lay;
    if lay.width <= 0.0 {
        return;
    }
    let Some(tex) = marking_texture(tex_dir, rgb.unwrap_or([232, 232, 224])) else { return };
    let mat = mesh.material(Some(tex));
    let at = |s: f64, x: f64| a.flat(s, x);
    let x = lay.x_b;
    let half = a.taper * 0.5;
    mesh.paint_strip(at(0.0, x), at(half, x), LINE_W, mat);
    let mut s = HATCH_STEP * 0.5;
    while s < half {
        // (each stripe slants on across the wedge to its far edge)
        let mut d = 0.0;
        for _ in 0..20 {
            d = (a.curve(s + d, lay.width) - 0.1).max(0.0);
        }
        if d >= 0.3 {
            mesh.paint_strip(at(s, x), at(s + d, x - d), HATCH_W, mat);
        }
        s += HATCH_STEP;
    }
    let mut s = half;
    while s < a.taper - 0.3 {
        mesh.paint_strip(at(s, x), at((s + BROAD_DASH.0).min(a.taper), x), BROAD_W, mat);
        s += BROAD_DASH.0 + BROAD_DASH.1;
    }
    mesh.paint_strip(at(a.taper, x), at(a.length, x), LINE_W, mat);
    // the arrows: one before the mouth, and one at the storage's start where it is long
    let storage = a.length - a.taper;
    let mut tails = vec![a.length - 1.5 - ARROW];
    if storage >= ARROW * 4.0 {
        tails.push(a.taper + 1.0);
    }
    let (fwd, rt) = (-roads::dir(a.out), -roads::right(a.out));
    for (k, l) in lanes_conn::lanes_of(lanes, a.arm, true).into_iter().enumerate() {
        let turns = lanes_conn::turns_of(lanes, ways, a.arm, k);
        let across = lay.sigma * l.side;
        for t in tails.iter().filter(|t| **t >= a.taper - 1e-6) {
            let tail = at(*t, across);
            for part in lanes_conn::arrow_shape(turns, ARROW, l.width * 0.5) {
                let shape: Vec<DVec2> = part.iter().map(|q| tail + rt * q.x + fwd * q.y).collect();
                mesh.paint_poly(&shape, mat);
            }
        }
    }
}

/// What the lane connector says of an arm: whether it can have a turning lane (else why not), and
/// whether its road has a raised median that can end as an island.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArmTurning {
    pub lane: Result<(), &'static str>,
    pub median: bool,
}

pub(super) fn arm_turning(doc: &Document, assets: &mut Assets, a: &Arm, g: &ArmGeo) -> ArmTurning {
    let Some(s) = doc.spline(a.key, a.id) else { return ArmTurning { lane: Err(""), median: false } };
    let Some(model) = assets.spline(&s.file) else { return ArmTurning { lane: Err(""), median: false } };
    let paint = road_paint(&model);
    let lane = layout(&model, s.mirror, a.at_end, g.road_z, Some(&paint), true).map(|_| ());
    let median = layout(&model, s.mirror, a.at_end, g.road_z, Some(&paint), false).is_ok();
    ArmTurning { lane, median }
}

/// The roads of a junction's arms fitted to the turning lanes asked for (`new`, against those it
/// has, `old`): an arm given one (or a longer one) is cut back by the length it takes, an arm
/// that gives one up (or keeps a shorter one) is carried on straight again by what it gave up.
/// One that cannot be laid (its road is of the wrong kind, or too short) is not asked any more,
/// and why is said. `touch` is told of each tile before it changes.
pub fn fit_roads(doc: &mut Document, assets: &mut Assets, arms: &mut [Arm], old: &[TurnLane], new: &mut Vec<TurnLane>, touch: &mut dyn FnMut(&Document, TileKey)) -> Vec<&'static str> {
    let mut problems = Vec::new();
    for a in arms.iter_mut() {
        let Some(g) = arm_geometry(doc, assets, a) else { continue };
        let was = asked(old, g.out);
        let outs: Vec<f64> = new.iter().map(|t| t.out).collect();
        let at = lanes_conn::arm_along(&outs, g.out);
        let now = at.map(|i| new[i]);
        let (l0, l1) = (was.map(|t| t.length()).unwrap_or(0.0), now.map(|t| t.length()).unwrap_or(0.0));
        if (l1 - l0).abs() < 0.05 {
            continue;
        }
        if l1 > l0 {
            let s = doc.spline(a.key, a.id).cloned();
            let model = s.as_ref().and_then(|s| assets.spline(&s.file));
            let fits = match (&s, &model, now) {
                (Some(s), Some(m), Some(t)) => layout(m, s.mirror, a.at_end, g.road_z, Some(&road_paint(m)), t.has_lane()).map(|_| ()),
                _ => Err(""),
            };
            let pieces = chain_from(doc, *a, l1 - l0 + 5.0);
            let room = pieces.iter().map(|p| p.2).sum::<f64>() >= l1 - l0 + 5.0;
            if fits.is_err() || !room {
                problems.push(match fits {
                    Err(e) if !e.is_empty() => e,
                    _ => tr("The road is too short before the junction for the turning lane", "Дорога перед перекрёстком слишком короткая для полосы поворота"),
                });
                // (it stays as it was)
                if let Some(i) = at {
                    match was {
                        Some(w) => new[i] = TurnLane { out: new[i].out, ..w },
                        None => {
                            new.remove(i);
                        }
                    }
                }
                continue;
            }
            for (k, _, _) in &pieces {
                touch(doc, *k);
            }
            if let Some((k, id, at_end)) = doc.trim(a.key, a.id, a.at_end, l1 - l0) {
                *a = Arm { key: k, id, at_end };
            }
        } else {
            carry_on(doc, a, l0 - l1, touch);
        }
    }
    problems
}

/// The pieces of the road from arm `a` away from the junction, as far as `most` m: (tile, id,
/// length).
fn chain_from(doc: &Document, a: Arm, most: f64) -> Vec<(TileKey, i64, f64)> {
    let (mut cur, mut total, mut out) = ((a.key, a.id, a.at_end), 0.0, Vec::new());
    for _ in 0..64 {
        let Some(s) = doc.spline(cur.0, cur.1) else { break };
        out.push((cur.0, cur.1, s.length));
        total += s.length;
        if total >= most {
            break;
        }
        let next = if cur.2 { s.prev_id } else { s.next_id };
        match doc.find_spline(next) {
            Some((nk, n)) => cur = (nk, n.id, n.next_id == cur.1),
            None => break,
        }
    }
    out
}

/// The road of arm `a` carried on `by` m straight on into the junction, a piece of its own type
/// linked to its end: what an approach took of it, given back. The arm is then that piece.
fn carry_on(doc: &mut Document, a: &mut Arm, by: f64, touch: &mut dyn FnMut(&Document, TileKey)) {
    let Some(s) = doc.spline(a.key, a.id).cloned() else { return };
    let c = SplineCurve::from_map(&s, tile_origin(a.key));
    let at = if a.at_end { s.length } else { 0.0 };
    let (p, h, slope) = (c.point_at(at), c.heading_at(at), c.slope_at(at));
    let start = if a.at_end { p } else { p - (roads::dir(h) * by).extend(slope * by) };
    let k = tile_of(start.truncate());
    let k = if doc.tiles.contains_key(&k) { k } else { a.key };
    touch(doc, k);
    touch(doc, a.key);
    let org = tile_origin(k);
    let id = doc.new_id();
    let tex = if a.at_end { s.tex_offset + s.length } else { s.tex_offset - by };
    let piece = MapSpline {
        id,
        prev_id: if a.at_end { s.id } else { 0 },
        next_id: if a.at_end { 0 } else { s.id },
        linked: false,
        pos: [start.x - org.x, start.y - org.y, start.z],
        heading: roads::norm_deg(h),
        length: by,
        radius: 0.0,
        grad_start: slope * 100.0,
        grad_end: slope * 100.0,
        delta_h: Some(slope * by),
        is_h: true,
        cant_start: 0.0,
        cant_end: 0.0,
        skew_start: 0.0,
        skew_end: 0.0,
        tex_offset: tex,
        map_chain_offset: s.map_chain_offset.map(|_| tex),
        deleted: false,
        ..s.clone()
    };
    if let Some(t) = doc.tiles.get_mut(&k) {
        t.tile.splines.push(piece);
        t.touch_content();
    }
    if let Some(t) = doc.tiles.get_mut(&a.key) {
        if let Some(q) = t.tile.splines.iter_mut().find(|q| q.id == s.id) {
            if a.at_end {
                q.next_id = id;
            } else {
                q.prev_id = id;
            }
        }
        t.touch_content();
    }
    *a = Arm { key: k, id, at_end: a.at_end };
}

#[cfg(test)]
mod tests;
