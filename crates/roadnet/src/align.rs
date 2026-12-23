//! Stage E — alignment. A street's axis fitted as OMSI splines: straights and circular arcs,
//! tangent-continuous at every joint, from a given start frame to a given end frame (the
//! junction arms' ends), following OSM's line within a tolerance, never sharper than the
//! road's minimum radius allows, without wobbles of tiny pieces.
//!
//! Owner: the alignment agent. See `docs/roadnet.md` for the contract.
//!
//! How (the road designer's "tangent – curve – tangent"):
//!
//! 1. OSM's line is cleaned (non-finite and doubled points dropped), its stretch behind a
//!    junction arm's end cut off, and sampled evenly. The node noise is estimated from it, and
//!    the working tolerance widened by it (noise is not followed).
//! 2. The samples are cut into straight runs (bottom-up: neighbouring runs are merged while
//!    one least-squares line still fits both within the tolerance). Each run is a *tangent*;
//!    a free end's tangent passes exactly through OSM's end point.
//! 3. Neighbouring tangents meet at points of intersection (PIs). Tangents that would make the
//!    polygon run backwards or fold are dropped. Each PI gets the largest circular arc that
//!    still follows the samples (never sharper than `min_radius` where the legs leave room);
//!    PIs turning the same way whose arcs overlap or leave only a scrap of straight between
//!    them are merged into one PI (one arc for one bend). Arcs that still overlap are shrunk
//!    to fit their legs; scraps of straight shorter than `min_piece` are eaten by the arcs.
//! 4. An end frame that agrees with the first tangent *is* that tangent (the street leaves
//!    the arm exactly). Otherwise the frame is joined onto the fitted chain by the gentlest
//!    connector found (an arc, straight + arc, or a biarc S/C) at the best place along it.
//! 5. Several such candidates (frame taken as tangent or joined; and the plain gentlest
//!    connector straight from frame to frame) are scored — deviation from OSM, sharpness,
//!    scraps, reversals of direction, number of pieces — and the best valid one is returned.
//!    Every candidate is checked: joints continuous, ends exact; the last resort is a biarc
//!    search between the two ends, which always finds something.

use crate::geom::{self, dir, heading_of, right, turn, Frame, Seg, V2};

/// How a street is to be fitted.
#[derive(Clone, Copy, Debug)]
pub struct Fit {
    /// The smallest radius allowed (m) (by the road's kind and speed).
    pub min_radius: f64,
    /// How far the fitted axis may stray from OSM's line (m), away from the ends.
    pub tolerance: f64,
    /// No piece shorter than this (m), save where the whole street is shorter.
    pub min_piece: f64,
}

impl Fit {
    /// The usual fit for a road of a class (0 main, 1 street, 2 service, 3 path) and its
    /// carriageway width.
    pub fn for_class(class: u8, width: f64) -> Fit {
        let min_radius = match class {
            0 => 40.0,
            1 => 15.0,
            2 => 7.0,
            _ => 3.0,
        };
        Fit { min_radius, tolerance: (width * 0.25).clamp(0.75, 3.0), min_piece: if class <= 1 { 4.0 } else { 2.0 } }
    }

    fn sane(self) -> Fit {
        let ok = |v: f64, d: f64, lo: f64, hi: f64| if v.is_finite() { v.clamp(lo, hi) } else { d };
        Fit { min_radius: ok(self.min_radius, 15.0, 0.5, 5000.0), tolerance: ok(self.tolerance, 1.5, 0.05, 50.0), min_piece: ok(self.min_piece, 2.0, 0.0, 200.0) }
    }
}

/// The axis `line` (OSM's, from the street's start to its end) fitted from `start` to `end`.
/// `start.heading` is the heading the street leaves `start` with; `end.heading` the heading
/// it arrives at `end` with (both along the direction of travel from start to end). Either
/// frame may be None: that end is free (it keeps OSM's point; its heading is fitted).
///
/// The result starts exactly at `start.at` with `start.heading` and ends exactly at `end.at`
/// with `end.heading` (within 1 mm and 0.01°), every joint continuous in position and
/// heading, every arc's |radius| ≥ `fit.min_radius` where the ends allow it — unless the
/// frames cannot be joined sensibly (see [`fit_checked`]): then the fail-safe chain of
/// [`Rejected`] is returned.
pub fn fit(line: &[V2], start: Option<Frame>, end: Option<Frame>, fit: Fit) -> Vec<Seg> {
    match fit_checked(line, start, end, fit) {
        Ok(segs) => segs,
        Err(r) => r.segs,
    }
}

/// Why the frames could not be joined as asked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    /// The chain could not arrive with the end frame's heading without looping (frames close
    /// together, or the end frame facing against the street): it starts exactly on the start
    /// frame and ends exactly on the end frame's point, arriving `by` degrees off its heading
    /// (+ right). Usable; the end is off its arm's heading.
    EndHeadingMissed { by: f64 },
    /// The same at the start: the start frame faces against the street; the chain ends
    /// exactly on the end frame and leaves the start frame's point `by` degrees off its heading.
    StartHeadingMissed { by: f64 },
    /// The end lies behind the start (both frames face away from each other, or a free end
    /// behind the start frame, or the two points coincide): no sensible street. `segs` is the
    /// shortest path between the two points (a straight, headings ignored, possibly empty).
    /// The street should be dropped.
    EndBehindStart,
}

/// A fit that does not meet its frames (see [`Problem`]); `segs` is the fail-safe chain.
#[derive(Clone, Debug)]
pub struct Rejected {
    pub segs: Vec<Seg>,
    pub problem: Problem,
}

/// [`fit`], saying when the frames could not be met. `Ok` chains meet both frames exactly and
/// are sane: their total |sweep| is at most |net heading change| + 180° and their length at
/// most 3 × the ends' distance + 20 m (both limits widened to what OSM's own line does, so a
/// real winding street passes). Anything else is never returned: `Err` carries the most
/// reasonable chain there is and why.
pub fn fit_checked(line: &[V2], start: Option<Frame>, end: Option<Frame>, fit: Fit) -> Result<Vec<Seg>, Rejected> {
    let fit = fit.sane();
    let start = start.filter(|f| f.at.is_finite() && f.heading.is_finite()).map(|f| Frame::new(f.at, f.heading));
    let end = end.filter(|f| f.at.is_finite() && f.heading.is_finite()).map(|f| Frame::new(f.at, f.heading));
    let mut pts: Vec<V2> = Vec::with_capacity(line.len());
    for p in line.iter().copied().filter(|p| p.is_finite()) {
        if pts.last().is_none_or(|q: &V2| (p - *q).length() > 1e-3) {
            pts.push(p);
        }
    }
    let (Some(p_start), Some(p_end)) = (start.map(|f| f.at).or(pts.first().copied()), end.map(|f| f.at).or(pts.last().copied())) else {
        return Ok(Vec::new());
    };
    // a free end with nothing to go to
    if (start.is_none() || end.is_none()) && (p_end - p_start).length() < 1e-3 && pts.len() < 3 {
        return Ok(Vec::new());
    }
    let data = data_of(&pts, start, end);
    let ctx = Ctx::new(&data, fit);
    let ends = (start.map_or(End::Point(p_start), End::Frame), end.map_or(End::Point(p_end), End::Frame));
    let lim = Limits::new(&pts, ends, fit);
    let mut best: Option<(f64, Vec<Seg>)> = None;
    let mut offer = |segs: Vec<Seg>, bonus: f64| {
        if !valid(&segs, ends) || !lim.sane(&segs) {
            return;
        }
        let c = score(&segs, &ctx.samples, &ctx) + bonus;
        if best.as_ref().is_none_or(|b| c < b.0) {
            best = Some((c, segs));
        }
    };
    if ctx.samples.len() >= 2 {
        for segs in fitted(&ctx, ends) {
            offer(segs, 0.0);
        }
    }
    // the plain connectors between the two ends (the only thing for a street with no data
    // between its frames)
    match ends {
        (End::Frame(a), End::Frame(b)) => {
            for k in connectors(a, b, &ctx, true) {
                offer(k, 0.0);
            }
        }
        (End::Frame(a), End::Point(q)) => {
            for k in to_point(a, q, &ctx) {
                offer(k, 0.0);
            }
        }
        (End::Point(q), End::Frame(b)) => {
            for k in to_point(b.reversed(), q, &ctx) {
                offer(reverse(&k), 0.0);
            }
        }
        (End::Point(a), End::Point(b)) => {
            if (b - a).length() > 1e-6 {
                offer(vec![Seg::straight(a, heading_of(b - a), (b - a).length())], 0.0);
            }
        }
    }
    if let Some((_, segs)) = best {
        return Ok(segs);
    }
    fail_safe(ends, &ctx, &lim)
}

/// How long and how winding a chain may be before it is a loop the frames forced on it.
struct Limits {
    /// Total |sweep| allowed beyond the net heading change (degrees).
    turn: f64,
    /// Both ends framed (else the net heading change is the chain's own choice and does not
    /// count).
    framed: bool,
    /// Length allowed.
    length: f64,
    /// How much OSM's own line turns (degrees, all its bends added up).
    osm_turn: f64,
    /// Arcs this sharp may not turn far (a frame facing against the street makes a hairpin
    /// of a few decimetres' radius).
    tight: f64,
}

impl Limits {
    fn new(pts: &[V2], ends: (End, End), fit: Fit) -> Limits {
        let dist = (ends.1.at() - ends.0.at()).length();
        // what OSM's own line does (simplified, so its node noise does not count)
        // (OSM's own nodes only: an end that is a frame is the frame's point, put there by the
        // caller, and must not count — a bad frame would widen the limits it is checked by)
        let lo = usize::from(matches!(ends.0, End::Frame(_)));
        let hi = pts.len() - usize::from(matches!(ends.1, End::Frame(_)));
        let inner: &[V2] = if hi >= lo + 3 { &pts[lo..hi] } else { &[] };
        let simple = simplify(inner, 0.3 * fit.tolerance);
        let mut osm_turn = 0.0;
        for w in simple.windows(3) {
            osm_turn += turn(heading_of(w[1] - w[0]), heading_of(w[2] - w[1])).abs();
        }
        let framed = matches!(ends, (End::Frame(_), End::Frame(_)));
        if let (End::Point(_), End::Point(_)) = ends {
            // no frames, nothing forced: whatever follows OSM
            return Limits { turn: f64::INFINITY, osm_turn, framed, tight: 0.0, length: f64::INFINITY };
        }
        let tight = if osm_turn >= 150.0 { 0.0 } else { 0.3 * fit.min_radius };
        Limits { turn: 180.0f64.max(osm_turn + 90.0), osm_turn, framed, tight, length: (3.0 * dist + 20.0).max(2.0 * geom::length(inner) + 20.0) }
    }

    fn sane(&self, segs: &[Seg]) -> bool {
        let (Some(a), Some(b)) = (segs.first(), segs.last()) else { return true };
        let net = if self.framed { turn(a.heading, b.end_heading()) } else { 0.0 };
        let sweep: f64 = segs.iter().map(|g| g.sweep().abs()).sum();
        // turning round the long way (a 270° left for the frames' 90° right) is a loop too,
        // unless OSM's own line turns that much
        let signed: f64 = segs.iter().map(|g| g.sweep()).sum();
        // (the chain's rotation is the frames' net turn plus whole turns: an extra one is a
        // loop unless OSM's own line turns that far)
        let long_way = self.framed && signed.abs() > net.abs() + 1.0 && signed.abs() > (self.osm_turn + 90.0).max(225.0);
        let hairpin = segs.iter().any(|g| g.radius != 0.0 && g.radius.abs() < self.tight && g.sweep().abs() > 60.0);
        sweep <= net.abs() + self.turn + 1e-6 && !long_way && !hairpin && geom::chain_length(segs) <= self.length
    }
}

/// Douglas–Peucker.
fn simplify(p: &[V2], tol: f64) -> Vec<V2> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut stack = vec![(0, p.len() - 1)];
    while let Some((lo, hi)) = stack.pop() {
        let (mut far, mut at) = (0.0, lo);
        for i in lo + 1..hi {
            let d = geom::dist_to_segment(p[i], p[lo], p[hi]);
            if d > far {
                far = d;
                at = i;
            }
        }
        if far > tol {
            keep[at] = true;
            stack.push((lo, at));
            stack.push((at, hi));
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

/// The ends could not be joined sanely as asked: the most reasonable chain there is.
fn fail_safe(ends: (End, End), ctx: &Ctx, lim: &Limits) -> Result<Vec<Seg>, Rejected> {
    let (pa, pb) = (ends.0.at(), ends.1.at());
    let v = pb - pa;
    let straight = || if v.length() < 1e-6 { Vec::new() } else { vec![Seg::straight(pa, heading_of(v), v.length())] };
    let behind = || Err(Rejected { segs: straight(), problem: Problem::EndBehindStart });
    if v.length() < 1e-3 {
        return behind();
    }
    let ahead_of = |f: Frame, w: V2| f.dir().dot(w) > 1e-6 * w.length();
    match ends {
        (End::Point(_), End::Point(_)) => Ok(straight()),
        (End::Frame(a), End::Point(_)) => {
            if !ahead_of(a, v) {
                return behind();
            }
            // one arc from the frame to the point (it turns less than 180°)
            let k = to_point(a, pb, ctx).into_iter().find(|k| valid(k, ends) && lim.sane(k));
            k.map(Ok).unwrap_or_else(behind)
        }
        (End::Point(_), End::Frame(b)) => {
            if !ahead_of(b, v) {
                return behind();
            }
            let k = to_point(b.reversed(), pa, ctx).into_iter().map(|k| reverse(&k)).find(|k| valid(k, ends) && lim.sane(k));
            k.map(Ok).unwrap_or_else(behind)
        }
        (End::Frame(a), End::Frame(b)) => {
            if ahead_of(a, v) {
                if let Some((k, by)) = missing_heading(a, b.at, b.heading, ctx, lim) {
                    return Err(Rejected { segs: k, problem: Problem::EndHeadingMissed { by } });
                }
            } else if ahead_of(b, v) {
                // the start frame is the bad one: solved from the end, backwards
                if let Some((k, by)) = missing_heading(b.reversed(), a.at, a.heading + 180.0, ctx, lim) {
                    return Err(Rejected { segs: reverse(&k), problem: Problem::StartHeadingMissed { by } });
                }
            }
            behind()
        }
    }
}

/// From frame `a` to the point `q`, arriving with a heading as near `want` as a sane chain
/// allows (stepping from `want` towards the heading of the single arc from `a` to `q`): the
/// chain and how far its arrival heading is off `want` (+ right).
fn missing_heading(a: Frame, q: V2, want: f64, ctx: &Ctx, lim: &Limits) -> Option<(Vec<Seg>, f64)> {
    let al = turn(a.heading, heading_of(q - a.at));
    let mirror = a.heading + 2.0 * al;
    let span = turn(want, mirror);
    let ok = |ch: &Vec<Seg>| ch.iter().map(|g| g.sweep().abs()).sum::<f64>() <= 180.0 + 1e-6 && lim.sane(ch);
    let mut best: Option<(f64, Vec<Seg>, f64)> = None;
    for k in 1..=20 {
        let h = geom::norm_deg(want + span * k as f64 / 20.0);
        let b = Frame::new(q, h);
        let ends = (End::Frame(a), End::Frame(b));
        let by = turn(want, h);
        for ch in connectors(a, b, ctx, false) {
            if !valid(&ch, ends) || !ok(&ch) {
                continue;
            }
            // gentle first, then as near the wanted heading as that allows
            let c = score(&ch, &ctx.samples, ctx) + 0.03 * by.abs();
            if best.as_ref().is_none_or(|x| c < x.0) {
                best = Some((c, ch, by));
            }
        }
    }
    if best.is_none() {
        // the single arc itself (it turns 2·al < 180°)
        for ch in to_point(a, q, ctx) {
            if valid(&ch, (End::Frame(a), End::Point(q))) {
                let by = turn(want, ch[ch.len() - 1].end_heading());
                best = Some((0.0, ch, by));
                break;
            }
        }
    }
    best.map(|b| (b.1, b.2))
}

// ---------------------------------------------------------------------------------------------
// ends, data and the working context

#[derive(Clone, Copy, Debug)]
enum End {
    /// A fixed frame (point and heading).
    Frame(Frame),
    /// A free end: the point is kept, the heading is fitted.
    Point(V2),
}

impl End {
    fn at(&self) -> V2 {
        match self {
            End::Frame(f) => f.at,
            End::Point(p) => *p,
        }
    }
}

/// OSM's points that tell where the street runs: the frames' own points (put there by the
/// caller) and whatever lies behind a frame (inside the junction) left out.
fn data_of(pts: &[V2], start: Option<Frame>, end: Option<Frame>) -> Vec<V2> {
    let mut lo = 0;
    let mut hi = pts.len();
    if let Some(f) = start {
        while lo < hi && (pts[lo] - f.at).dot(f.dir()) < 0.5 && (pts[lo] - f.at).length() < 80.0 {
            lo += 1;
        }
    }
    if let Some(f) = end {
        while hi > lo && (f.at - pts[hi - 1]).dot(f.dir()) < 0.5 && (pts[hi - 1] - f.at).length() < 80.0 {
            hi -= 1;
        }
    }
    pts[lo..hi].to_vec()
}

struct Ctx {
    fit: Fit,
    /// The working tolerance: `fit.tolerance` widened by the line's node noise.
    tol: f64,
    /// OSM's line sampled evenly (its own nodes kept).
    samples: Vec<V2>,
}

impl Ctx {
    fn new(data: &[V2], fit: Fit) -> Ctx {
        let total = geom::length(data);
        let step = (total / 300.0).max(1.5);
        let mut samples = Vec::new();
        for (i, w) in data.windows(2).enumerate() {
            let l = (w[1] - w[0]).length();
            let n = ((l / step).ceil() as usize).max(1);
            let skip = usize::from(i > 0);
            for k in skip..=n {
                samples.push(w[0] + (w[1] - w[0]) * (k as f64 / n as f64));
            }
        }
        if data.len() == 1 {
            samples.push(data[0]);
        }
        let sigma = noise(data);
        let tol = fit.tolerance + 1.5 * sigma;
        Ctx { fit, tol, samples }
    }
}

/// The node noise of a line (m, a standard deviation): from how far each node lies off the
/// chord of its neighbours, where the nodes are close enough together for that to be noise
/// rather than a bend.
fn noise(p: &[V2]) -> f64 {
    let mut e: Vec<f64> = Vec::new();
    for w in p.windows(3) {
        let (a, b, c) = (w[0], w[1], w[2]);
        let (la, lc) = ((b - a).length(), (c - b).length());
        if la > 40.0 || lc > 40.0 || la < 0.5 || lc < 0.5 {
            continue;
        }
        e.push(geom::dist_to_segment(b, a, c));
    }
    if e.len() < 5 {
        return 0.0;
    }
    e.sort_by(f64::total_cmp);
    (e[e.len() / 2] / 0.83).min(1.5)
}

// ---------------------------------------------------------------------------------------------
// pieces: distances, projections, chains

/// Distance from `p` to a piece, and the station (m along it) of the nearest point.
fn near_piece(g: &Seg, p: V2) -> (f64, f64) {
    if g.radius == 0.0 {
        let d = dir(g.heading);
        let s = (p - g.start).dot(d).clamp(0.0, g.length);
        return ((g.start + d * s - p).length(), s);
    }
    let r = g.radius;
    let c = g.start + right(g.heading) * r;
    let (u, v) = (g.start - c, p - c);
    // angle from u to v in the piece's turning sense (right turn: clockwise)
    let mut th = u.perp_dot(v).atan2(u.dot(v));
    if r > 0.0 {
        th = -th;
    }
    if th < 0.0 {
        th += std::f64::consts::TAU;
    }
    let sweep = g.length / r.abs();
    if th <= sweep {
        return ((v.length() - r.abs()).abs(), th * r.abs());
    }
    let (d0, d1) = ((p - g.start).length(), (p - g.end()).length());
    if d0 <= d1 { (d0, 0.0) } else { (d1, g.length) }
}

/// Distance from `p` to a chain and the station of the nearest point.
fn near_chain(segs: &[Seg], p: V2) -> (f64, f64) {
    let mut best = (f64::INFINITY, 0.0);
    let mut s0 = 0.0;
    for g in segs {
        let (d, s) = near_piece(g, p);
        if d < best.0 {
            best = (d, s0 + s);
        }
        s0 += g.length;
    }
    best
}

/// A piece made ready for many distance queries.
#[derive(Clone, Copy)]
enum Geo {
    Line { a: V2, d: V2, len: f64 },
    Arc { c: V2, r: f64, u: V2, w: V2, sgn: f64, big: bool, a: V2, b: V2 },
}

impl Geo {
    fn of(g: &Seg) -> Geo {
        if g.radius == 0.0 || g.length <= 0.0 {
            return Geo::Line { a: g.start, d: dir(g.heading), len: g.length };
        }
        let c = g.start + right(g.heading) * g.radius;
        let r = g.radius.abs();
        let e = g.end();
        let sweep = g.length / r;
        Geo::Arc { c, r, u: (g.start - c) / r, w: (e - c) / r, sgn: if g.radius > 0.0 { -1.0 } else { 1.0 }, big: sweep > std::f64::consts::PI, a: g.start, b: e }
    }

    fn dist(&self, p: V2) -> f64 {
        match *self {
            Geo::Line { a, d, len } => {
                let s = (p - a).dot(d).clamp(0.0, len);
                (a + d * s - p).length()
            }
            Geo::Arc { c, r, u, w, sgn, big, a, b } => {
                let v = p - c;
                // (crossings in the arc's turning sense)
                let x = |m: V2, n: V2| sgn * m.perp_dot(n);
                let inside = if big { !(x(w, v) > 0.0 && x(v, u) > 0.0) } else { x(u, v) >= 0.0 && x(v, w) >= 0.0 };
                if inside {
                    (v.length() - r).abs()
                } else {
                    (p - a).length().min((p - b).length())
                }
            }
        }
    }
}

fn chain_dist(geos: &[Geo], p: V2) -> f64 {
    geos.iter().map(|g| g.dist(p)).fold(f64::INFINITY, f64::min)
}

/// Each piece's start re-put on the previous one's end (rounding never opens a joint).
fn rechain(segs: &mut [Seg]) {
    for i in 1..segs.len() {
        let (e, h) = (segs[i - 1].end(), segs[i - 1].end_heading());
        segs[i].start = e;
        segs[i].heading = h;
    }
}

/// A chain run the other way.
fn reverse(segs: &[Seg]) -> Vec<Seg> {
    let mut out: Vec<Seg> = segs.iter().rev().map(|g| g.reversed()).collect();
    rechain(&mut out);
    out
}

/// The chain from `s` metres along it to its end.
fn chain_from(segs: &[Seg], s: f64) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut left = s.max(0.0);
    for g in segs {
        if !out.is_empty() {
            out.push(*g);
            continue;
        }
        if left < g.length - 1e-9 {
            let f = Frame::new(g.point(left), g.heading_at(left));
            out.push(Seg { start: f.at, heading: f.heading, length: g.length - left, radius: g.radius });
        } else {
            left -= g.length;
        }
    }
    out
}

/// An arc (or straight) leaving `at` with heading `h`, turning `sweep` degrees (+ right) on
/// radius `r` (> 0).
fn arc(at: V2, h: f64, r: f64, sweep: f64) -> Seg {
    if sweep.abs() < 1e-9 {
        return Seg::straight(at, h, 0.0);
    }
    Seg { start: at, heading: geom::norm_deg(h), length: r * sweep.to_radians().abs(), radius: r * sweep.signum() }
}

/// The chain through a polygon of PIs: from `p0` (leaving with heading `h0`) by way of each
/// PI `xs[k]`, whose arc has tangent length `ts[k]`, to `pn`. None where the tangents do not
/// fit their legs.
fn emit(p0: V2, h0: f64, xs: &[V2], ts: &[f64], pn: V2) -> Option<Vec<Seg>> {
    let mut pts = Vec::with_capacity(xs.len() + 2);
    pts.push(p0);
    pts.extend_from_slice(xs);
    pts.push(pn);
    let mut out = Vec::new();
    let mut cur = p0;
    for k in 0..xs.len() {
        let (a, x, b) = (pts[k], pts[k + 1], pts[k + 2]);
        let din = (x - a).try_normalize()?;
        let dout = (b - x).try_normalize()?;
        let (hin, hout) = (heading_of(din), heading_of(dout));
        let delta = turn(hin, hout);
        let t = ts[k];
        if !t.is_finite() || t < 0.0 || delta.abs() > 179.9 {
            return None;
        }
        let tc = x - din * t;
        let sl = (tc - cur).dot(din);
        if sl < -1e-6 {
            return None;
        }
        if sl > 1e-9 {
            out.push(Seg::straight(cur, hin, sl));
        }
        if t > 1e-12 {
            let dr = delta.to_radians().abs();
            if dr < 1e-9 {
                out.push(Seg::straight(tc, hin, 2.0 * t));
            } else {
                let r = t / (dr / 2.0).tan();
                out.push(Seg { start: tc, heading: hin, length: r * dr, radius: r * delta.signum() });
            }
        }
        cur = x + dout * t;
    }
    let n = pts.len();
    let dl = (pts[n - 1] - pts[n - 2]).try_normalize().unwrap_or(dir(h0));
    let sl = (pn - cur).dot(dl);
    if sl < -1e-6 {
        return None;
    }
    if sl > 1e-9 {
        out.push(Seg::straight(cur, heading_of(dl), sl));
    }
    if let Some(g) = out.first_mut() {
        if turn(g.heading, h0).abs() > 0.01 || (g.start - p0).length() > 1e-6 {
            return None;
        }
        g.start = p0;
        g.heading = geom::norm_deg(h0);
    }
    rechain(&mut out);
    Some(out)
}

/// Does a chain join the two ends exactly, every joint closed, nothing non-finite?
fn valid(segs: &[Seg], ends: (End, End)) -> bool {
    let Some(first) = segs.first() else { return false };
    let last = segs[segs.len() - 1];
    if segs.iter().any(|g| !(g.start.is_finite() && g.heading.is_finite() && g.length.is_finite() && g.radius.is_finite()) || g.length < 0.0) {
        return false;
    }
    let (gap, brk) = geom::chain_joints(segs);
    if gap > 1e-4 || brk > 0.002 {
        return false;
    }
    let close = |p: V2, q: V2| (p - q).length() < 5e-4;
    let ok_start = match ends.0 {
        End::Frame(f) => close(first.start, f.at) && turn(first.heading, f.heading).abs() < 0.005,
        End::Point(p) => close(first.start, p),
    };
    let ok_end = match ends.1 {
        End::Frame(f) => close(last.end(), f.at) && turn(last.end_heading(), f.heading).abs() < 0.005,
        End::Point(p) => close(last.end(), p),
    };
    ok_start && ok_end
}

// ---------------------------------------------------------------------------------------------
// scoring

/// How bad a chain is (lower is better): straying from OSM beyond the tolerance above all,
/// then arcs sharper than allowed, scraps, reversals of direction, sharpness and the number of
/// pieces.
fn score(segs: &[Seg], samples: &[V2], ctx: &Ctx) -> f64 {
    let fit = ctx.fit;
    let mut c = 0.0;
    let geos: Vec<Geo> = segs.iter().map(Geo::of).collect();
    let mut dev: f64 = 0.0;
    for p in samples {
        dev = dev.max(chain_dist(&geos, *p));
    }
    c += if dev <= ctx.tol { 0.3 * dev / fit.tolerance } else { 0.3 * ctx.tol / fit.tolerance + 6.0 * (dev - ctx.tol) / fit.tolerance };
    let total = geom::chain_length(segs);
    c += 0.15 * segs.len() as f64;
    let mut last_turn: Option<f64> = None;
    for g in segs {
        if g.radius != 0.0 {
            let r = g.radius.abs();
            if r < fit.min_radius * 0.999 {
                c += 1.0 + 4.0 * (fit.min_radius / r - 1.0);
            }
            c += 0.3 * (fit.min_radius / r).min(5.0);
        }
        if g.length < fit.min_piece && total > fit.min_piece * 1.5 {
            c += 1.0 * (1.0 - g.length / fit.min_piece);
        }
        // reversals: arcs of opposite hands with no straight of a piece's length between
        let sw = g.sweep().to_radians();
        if g.radius != 0.0 {
            if let Some(prev) = last_turn {
                if prev * sw < 0.0 {
                    c += 0.3 + 1.5 * prev.abs().min(sw.abs());
                }
            }
            last_turn = Some(sw);
        } else if g.length >= fit.min_piece.max(1.0) {
            last_turn = None;
        }
    }
    c
}

// ---------------------------------------------------------------------------------------------
// connectors between frames

/// Candidate chains joining frame `a` to frame `b`: a straight, one arc with a straight, the
/// family of biarcs (C or S) and, for frames that face away, a turn and then a biarc.
fn connectors(a: Frame, b: Frame, ctx: &Ctx, turns: bool) -> Vec<Vec<Seg>> {
    let mut out = Vec::new();
    let v = b.at - a.at;
    let c = v.length();
    let (ta, tb) = (a.dir(), b.dir());
    if c < 1e-6 {
        if turn(a.heading, b.heading).abs() < 0.001 {
            return vec![Vec::new()];
        }
    } else if turn(a.heading, b.heading).abs() < 1e-4 && ta.perp_dot(v).abs() < 1e-5 && ta.dot(v) > 0.0 {
        out.push(vec![Seg::straight(a.at, a.heading, ta.dot(v))]);
        return out;
    }
    // one PI: straight and arc (or arc and straight)
    if let Some((s, t)) = geom::line_cross(a.at, ta, b.at, -tb) {
        if s > 1e-6 && t > 1e-6 {
            let x = a.at + ta * s;
            let tmax = s.min(t);
            for f in [1.0, 0.7, 0.45] {
                if let Some(k) = emit(a.at, a.heading, &[x], &[tmax * f], b.at) {
                    out.push(k);
                }
            }
        }
    }
    // biarcs
    for d1 in biarc_lengths(c) {
        if let Some(k) = biarc(a, b, d1) {
            out.push(k);
        }
    }
    if out.is_empty() && turns {
        // a turn first, then a biarc
        for r in [ctx.fit.min_radius, ctx.fit.min_radius * 2.0, (c * 0.5).max(0.5)] {
            for sweep in [30.0, 60.0, 90.0, 120.0, 150.0, 180.0, -30.0, -60.0, -90.0, -120.0, -150.0, -180.0] {
                let g = arc(a.at, a.heading, r, sweep);
                let f = g.end_frame();
                for d1 in biarc_lengths((b.at - f.at).length()) {
                    if let Some(k) = biarc(f, b, d1) {
                        let mut ch = vec![g];
                        ch.extend(k);
                        rechain(&mut ch);
                        out.push(ch);
                    }
                }
            }
        }
    }
    out
}

fn biarc_lengths(c: f64) -> [f64; 9] {
    [0.08, 0.15, 0.25, 0.35, 0.5, 0.7, 1.0, 1.5, 2.5].map(|f| f * c.max(1e-3))
}

/// The biarc from `a` to `b` whose first tangent is `d1` long (None where there is none with
/// both tangents positive).
fn biarc(a: Frame, b: Frame, d1: f64) -> Option<Vec<Seg>> {
    let (ta, tb) = (a.dir(), b.dir());
    let w = b.at - a.at - ta * d1;
    let den = 2.0 * (w.dot(tb) + d1);
    if den.abs() < 1e-12 {
        return None;
    }
    let d2 = (w.dot(w) - d1 * d1) / den;
    if !(d2 > 1e-6 && d2.is_finite()) {
        return None;
    }
    let q0 = a.at + ta * d1;
    let q1 = b.at - tb * d2;
    if ((q1 - q0).length() - (d1 + d2)).abs() > 1e-6 * (1.0 + d1 + d2) {
        return None;
    }
    let k = emit(a.at, a.heading, &[q0, q1], &[d1, d2], b.at)?;
    let e = k.last()?;
    ((e.end() - b.at).length() < 1e-5 && turn(e.end_heading(), b.heading).abs() < 1e-4).then_some(k)
}

/// Candidate chains from frame `a` to the point `q` (the end heading free): one arc, or the
/// sharpest allowed arc and a straight.
fn to_point(a: Frame, q: V2, ctx: &Ctx) -> Vec<Vec<Seg>> {
    let mut out = Vec::new();
    let v = q - a.at;
    let c = v.length();
    if c < 1e-6 {
        return out;
    }
    // the angle from the heading to the chord (+ right)
    let al = turn(a.heading, heading_of(v));
    if al.abs() < 1e-7 {
        out.push(vec![Seg::straight(a.at, a.heading, c)]);
        return out;
    }
    if al.abs() < 179.0 {
        let r = c / (2.0 * al.to_radians().abs().sin());
        out.push(vec![arc(a.at, a.heading, r, 2.0 * al)]);
    }
    // arc of radius r then a straight to q
    let side = al.signum();
    for r in [ctx.fit.min_radius, ctx.fit.min_radius * 2.0, ctx.fit.min_radius * 4.0] {
        let cen = a.at + right(a.heading) * (r * side);
        let qc = q - cen;
        let l = qc.length();
        if l <= r * 1.0001 {
            continue;
        }
        // the tangent point: the heading there points at q
        let mut best: Option<Vec<Seg>> = None;
        for sgn in [1.0, -1.0] {
            let ang = sgn * (r / l).acos();
            let u = qc / l;
            let (s, co) = ang.sin_cos();
            let pr = cen + V2::new(u.x * co - u.y * s, u.x * s + u.y * co) * r;
            // the travel direction at pr: right turns run clockwise round the centre
            let rad = (pr - cen) / r;
            let tdir = if side > 0.0 { V2::new(rad.y, -rad.x) } else { V2::new(-rad.y, rad.x) };
            if (q - pr).dot(tdir) <= 0.0 {
                continue;
            }
            let sweep = turn(a.heading, heading_of(tdir));
            let mut sw = sweep;
            if sw * side < 0.0 {
                sw += 360.0 * side;
            }
            let g = arc(a.at, a.heading, r, sw);
            let e = g.end_frame();
            let rest = (q - e.at).dot(e.dir());
            if rest <= 0.0 {
                continue;
            }
            let mut ch = vec![g, Seg::straight(e.at, e.heading, rest)];
            rechain(&mut ch);
            if best.as_ref().is_none_or(|b| geom::chain_length(b) > geom::chain_length(&ch)) {
                best = Some(ch);
            }
        }
        out.extend(best);
    }
    out
}

// ---------------------------------------------------------------------------------------------
// straight runs

#[derive(Clone, Copy, Default)]
struct Mom {
    n: f64,
    sx: f64,
    sy: f64,
    sxx: f64,
    sxy: f64,
    syy: f64,
}

impl Mom {
    fn of(p: V2) -> Mom {
        Mom { n: 1.0, sx: p.x, sy: p.y, sxx: p.x * p.x, sxy: p.x * p.y, syy: p.y * p.y }
    }
    fn plus(self, o: Mom) -> Mom {
        Mom { n: self.n + o.n, sx: self.sx + o.sx, sy: self.sy + o.sy, sxx: self.sxx + o.sxx, sxy: self.sxy + o.sxy, syy: self.syy + o.syy }
    }
    fn minus(self, o: Mom) -> Mom {
        Mom { n: self.n - o.n, sx: self.sx - o.sx, sy: self.sy - o.sy, sxx: self.sxx - o.sxx, sxy: self.sxy - o.sxy, syy: self.syy - o.syy }
    }
}

/// The samples' moments, cumulative (`pre[i]` over samples `0..i`).
fn prefix(samples: &[V2]) -> Vec<Mom> {
    let mut pre = vec![Mom::default()];
    for p in samples {
        let m = pre[pre.len() - 1].plus(Mom::of(*p));
        pre.push(m);
    }
    pre
}

/// The least-squares line through samples `lo..=hi` (through `pin` when given), as (point,
/// unit direction along the samples' order).
fn line_fit(samples: &[V2], pre: &[Mom], lo: usize, hi: usize, pins: (Option<V2>, Option<V2>)) -> (V2, V2) {
    let along = samples[hi] - samples[lo];
    let orient = |d: V2| if d.dot(along) < 0.0 { -d } else { d };
    if let (Some(a), Some(b)) = pins {
        let d = (b - a).normalize_or(along.normalize_or(V2::Y));
        return (a, orient(d));
    }
    let (c, d) = fit_mom(pre[hi + 1].minus(pre[lo]), pins.0.or(pins.1));
    (c, orient(d.unwrap_or(along.normalize_or(V2::Y))))
}

/// The least-squares line of points by their moments (through `pin` when given): a point and
/// a unit direction (None when the points give none).
fn fit_mom(m: Mom, pin: Option<V2>) -> (V2, Option<V2>) {
    let c = pin.unwrap_or(V2::new(m.sx / m.n, m.sy / m.n));
    let cxx = m.sxx - 2.0 * c.x * m.sx + m.n * c.x * c.x;
    let cyy = m.syy - 2.0 * c.y * m.sy + m.n * c.y * c.y;
    let cxy = m.sxy - c.x * m.sy - c.y * m.sx + m.n * c.x * c.y;
    let th = 0.5 * (2.0 * cxy).atan2(cxx - cyy);
    let d = V2::new(th.cos(), th.sin());
    (c, d.is_finite().then_some(d))
}

fn line_dev(samples: &[V2], lo: usize, hi: usize, p: V2, d: V2) -> f64 {
    samples[lo..=hi].iter().map(|q| (*q - p).perp_dot(d).abs()).fold(0.0, f64::max)
}

/// The samples cut into straight runs `(lo, hi)` (neighbours share their joining sample).
fn runs(samples: &[V2], pre: &[Mom], pins: (Option<V2>, Option<V2>), tol: f64) -> Vec<(usize, usize)> {
    let last = samples.len() - 1;
    let pins_of = |lo: usize, hi: usize| (if lo == 0 { pins.0 } else { None }, if hi == last { pins.1 } else { None });
    let cost = |lo: usize, hi: usize| {
        let (p, d) = line_fit(samples, pre, lo, hi, pins_of(lo, hi));
        line_dev(samples, lo, hi, p, d)
    };
    let mut rs: Vec<(usize, usize)> = (0..last).map(|i| (i, i + 1)).collect();
    let mut mc: Vec<f64> = (0..rs.len().saturating_sub(1)).map(|i| cost(rs[i].0, rs[i + 1].1)).collect();
    while let Some((i, c)) = mc.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1)) {
        if c > tol {
            break;
        }
        rs[i] = (rs[i].0, rs[i + 1].1);
        rs.remove(i + 1);
        mc.remove(i);
        if i > 0 {
            mc[i - 1] = cost(rs[i - 1].0, rs[i].1);
        }
        if i < mc.len() {
            mc[i] = cost(rs[i].0, rs[i + 1].1);
        }
    }
    rs
}

// ---------------------------------------------------------------------------------------------
// the tangent polygon

#[derive(Clone, Copy, Debug)]
struct Leg {
    p: V2,
    d: V2,
    lo: usize,
    hi: usize,
    kind: Kind,
    id: usize,
}

impl Leg {
    fn removable(&self) -> bool {
        self.kind == Kind::Data
    }

    fn mid(&self) -> usize {
        (self.lo + self.hi) / 2
    }
}

/// How the chain starts or ends in the polygon: on a frame (the leg is the frame's ray), on a
/// kept point (the leg passes through it), or loose (where the leg passes the data's end).
#[derive(Clone, Copy, Debug)]
enum PEnd {
    Frame(Frame),
    Pin(V2),
    Loose,
}

struct Poly {
    p0: V2,
    xs: Vec<V2>,
    pn: V2,
}

fn foot(p: V2, l: &Leg) -> V2 {
    l.p + l.d * (p - l.p).dot(l.d)
}

fn remove_leg(legs: &mut Vec<Leg>, j: usize) {
    let (lo, hi, mid) = (legs[j].lo, legs[j].hi, legs[j].mid());
    if j > 0 {
        let h = if j + 1 == legs.len() { hi } else { mid };
        legs[j - 1].hi = legs[j - 1].hi.max(h);
    }
    if j + 1 < legs.len() {
        let l = if j == 0 { lo } else { mid };
        legs[j + 1].lo = legs[j + 1].lo.min(l);
    }
    legs.remove(j);
}

/// The PIs of the legs, dropping legs that make the polygon run backwards, fold or meet a
/// parallel neighbour. None where no polygon is left.
fn polygon(legs: &mut Vec<Leg>, ends: (PEnd, PEnd), samples: &[V2]) -> Option<Poly> {
    for _ in 0..(legs.len() * 3 + 6) {
        let n = legs.len();
        if n == 0 {
            return None;
        }
        let p0 = match ends.0 {
            PEnd::Frame(f) => f.at,
            PEnd::Pin(p) => p,
            PEnd::Loose => foot(samples[legs[0].lo], &legs[0]),
        };
        let pn = match ends.1 {
            PEnd::Frame(f) => f.at,
            PEnd::Pin(p) => p,
            PEnd::Loose => foot(samples[legs[n - 1].hi], &legs[n - 1]),
        };
        if n == 1 {
            let l = &legs[0];
            let ok = (pn - p0).dot(l.d) > 1e-6 && (pn - l.p).perp_dot(l.d).abs() < 1e-4 && (p0 - l.p).perp_dot(l.d).abs() < 1e-4;
            return ok.then(|| Poly { p0, xs: Vec::new(), pn });
        }
        // the first problem found, as the legs that could go
        let mut problem: Option<Vec<usize>> = None;
        let mut xs = Vec::with_capacity(n - 1);
        for i in 1..n {
            let (a, b) = (&legs[i - 1], &legs[i]);
            let sin = a.d.perp_dot(b.d);
            if sin.abs() < 1e-6 {
                let off = (b.p - a.p).perp_dot(a.d).abs();
                if off < 1e-4 && a.d.dot(b.d) > 0.0 && !a.removable() && !b.removable() && n == 2 {
                    // two frames on one line: one leg
                    legs.remove(1);
                    problem = Some(Vec::new());
                } else {
                    problem = Some(vec![i - 1, i]);
                }
                break;
            }
            match geom::line_cross(a.p, a.d, b.p, b.d) {
                Some((s, _)) => xs.push(a.p + a.d * s),
                None => {
                    problem = Some(vec![i - 1, i]);
                    break;
                }
            }
        }
        if problem.is_none() {
            // legs that run backwards, PIs that fold back
            let mut pts = vec![p0];
            pts.extend_from_slice(&xs);
            pts.push(pn);
            for j in 0..n {
                let len = (pts[j + 1] - pts[j]).dot(legs[j].d);
                if len <= 1e-3 {
                    problem = Some(if j == 0 { vec![0, 1] } else if j == n - 1 { vec![n - 1, n - 2] } else { vec![j, j - 1, j + 1] });
                    break;
                }
            }
            if problem.is_none() {
                for i in 1..n {
                    if legs[i - 1].d.dot(legs[i].d) < -0.985 {
                        problem = Some(vec![i - 1, i]);
                        break;
                    }
                }
            }
        }
        match problem {
            None => return Some(Poly { p0, xs, pn }),
            Some(c) if c.is_empty() => continue,
            Some(c) => {
                // the first removable of the candidates (a reversed leg itself first), else the
                // removable one with fewer samples
                let first = c[0];
                let pick = if legs[first].removable() && c.len() != 2 {
                    Some(first)
                } else {
                    c.iter().copied().filter(|&j| legs[j].removable()).min_by_key(|&j| legs[j].hi - legs[j].lo)
                };
                let j = pick?;
                remove_leg(legs, j);
            }
        }
    }
    None
}

/// Around PI `k` of a polygon: (previous point, the PI, next point).
fn around(poly: &Poly, k: usize) -> (V2, V2, V2) {
    let prev = if k == 0 { poly.p0 } else { poly.xs[k - 1] };
    let next = if k + 1 == poly.xs.len() { poly.pn } else { poly.xs[k + 1] };
    (prev, poly.xs[k], next)
}

/// The turn at a PI (degrees, + right).
fn deflection(prev: V2, x: V2, next: V2) -> f64 {
    turn(heading_of(x - prev), heading_of(next - x))
}

/// How far the samples `lo..=hi` stray from the straight–arc–straight round a PI whose arc
/// has tangent length `t`: the largest distance and the sum of squares.
fn pi_dev(samples: &[V2], lo: usize, hi: usize, prev: V2, x: V2, next: V2, t: f64) -> (f64, f64) {
    let din = (x - prev).normalize_or(V2::Y);
    let dout = (next - x).normalize_or(V2::Y);
    let (hin, hout) = (heading_of(din), heading_of(dout));
    let delta = turn(hin, hout);
    let tc = x - din * t;
    let ct = x + dout * t;
    let a = Seg::straight(prev, hin, (tc - prev).dot(din).max(0.0));
    let dr = delta.to_radians().abs();
    let g = if dr < 1e-9 || t <= 0.0 {
        Seg::straight(tc, hin, 2.0 * t)
    } else {
        let r = t / (dr / 2.0).tan();
        Seg { start: tc, heading: hin, length: r * dr, radius: r * delta.signum() }
    };
    let b = Seg::straight(ct, hout, (next - ct).dot(dout).max(0.0));
    let geos = [Geo::of(&a), Geo::of(&g), Geo::of(&b)];
    let (mut m, mut ss) = (0.0f64, 0.0);
    for q in &samples[lo..=hi.min(samples.len() - 1)] {
        let d = chain_dist(&geos, *q);
        m = m.max(d);
        ss += d * d;
    }
    (m, ss)
}

/// The tangent length a PI's arc would like (the largest arc that still follows the samples,
/// not sharper than allowed where the legs leave room), and the samples' deviation with it.
fn pi_tangent(samples: &[V2], lo: usize, hi: usize, prev: V2, x: V2, next: V2, ctx: &Ctx) -> (f64, f64) {
    let delta = deflection(prev, x, next).to_radians().abs();
    let tmax = (x - prev).length().min((next - x).length());
    let dev = |t: f64| pi_dev(samples, lo, hi, prev, x, next, t);
    if delta < 1e-9 {
        return (tmax, 0.0);
    }
    let tn = (delta / 2.0).tan();
    let tlo = (ctx.fit.min_radius * tn).min(tmax);
    if tmax - tlo < 1e-6 {
        return (tmax, dev(tmax).0);
    }
    const N: usize = 16;
    let ratio = (tmax / tlo).max(1.0);
    let ts: Vec<f64> = (0..=N).map(|k| tlo * ratio.powf(k as f64 / N as f64)).collect();
    let devs: Vec<(f64, f64)> = ts.iter().map(|&t| dev(t)).collect();
    let kls = (0..=N).min_by(|&a, &b| devs[a].1.total_cmp(&devs[b].1)).unwrap_or(0);
    if kls > 0 && kls < N && devs[kls].0 <= ctx.tol.max(devs[0].0) {
        // the samples draw a bend of their own: its least-squares radius
        let (mut a, mut b) = (ts[kls - 1].ln(), ts[kls + 1].ln());
        for _ in 0..12 {
            let (m1, m2) = (a + (b - a) * 0.382, a + (b - a) * 0.618);
            if dev(m1.exp()).1 <= dev(m2.exp()).1 {
                b = m2;
            } else {
                a = m1;
            }
        }
        let t = ((a + b) / 2.0).exp();
        return (t, dev(t).0);
    }
    if kls == N {
        return (ts[N], devs[N].0);
    }
    // a corner drawn sharp (or a bend sharper than allowed): the largest arc within the
    // tolerance
    let dmin = devs.iter().map(|d| d.0).fold(f64::INFINITY, f64::min);
    if dmin > (4.0 * ctx.tol).max(10.0) {
        // even the sharpest allowed arc leaves OSM far behind (a hairpin drawn with one node):
        // sharper, down to a third of the allowed radius, rather than a road somewhere else
        let hard = (ctx.fit.min_radius * 0.35).max(2.0) * tn;
        if hard < tlo {
            let k = 8;
            let r = tlo / hard;
            let low: Vec<(f64, f64)> = (0..k).map(|i| hard * r.powf(i as f64 / k as f64)).map(|t| (t, dev(t).0)).collect();
            let pick = low.iter().rev().find(|x| x.1 <= ctx.tol).or_else(|| low.iter().min_by(|a, b| a.1.total_cmp(&b.1)));
            if let Some(&(t, d)) = pick {
                if d < dmin {
                    return (t, d);
                }
            }
        }
    }
    let allow = if dmin <= ctx.tol { ctx.tol } else { dmin + 0.25 * ctx.fit.tolerance };
    let Some(k) = (0..=N).rev().find(|&k| devs[k].0 <= allow) else { return (ts[0], devs[0].0) };
    if k == N {
        return (ts[N], devs[N].0);
    }
    // refine between ts[k] (fits) and ts[k+1] (does not)
    let (mut a, mut b, mut da) = (ts[k], ts[k + 1], devs[k].0);
    for _ in 0..6 {
        let m = (a * b).sqrt();
        let dm = dev(m).0;
        if dm <= allow {
            a = m;
            da = dm;
        } else {
            b = m;
        }
    }
    (a, da)
}

/// What a leg is: fitted to the data, fitted through a kept end point, or a frame's ray.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Data,
    Pin(V2),
    Frame,
}

/// The tangent lengths PIs would like, remembered (the polygon is rebuilt many times).
type TanKey = (V2, V2, V2, usize, usize);

#[derive(Default)]
struct Tangents {
    memo: Vec<(TanKey, (f64, f64))>,
}

impl Tangents {
    fn get(&mut self, ctx: &Ctx, lo: usize, hi: usize, prev: V2, x: V2, next: V2) -> (f64, f64) {
        let key = (prev, x, next, lo, hi);
        if let Some((_, v)) = self.memo.iter().find(|(k, _)| *k == key) {
            return *v;
        }
        let v = pi_tangent(&ctx.samples, lo, hi, prev, x, next, ctx);
        self.memo.push((key, v));
        v
    }
}

/// The chain fitted to the data from `e0` to `e1` (each a frame taken as the first/last
/// tangent, a kept point, or loose).
fn tangent_chain(ctx: &Ctx, rs: &[(usize, usize)], pre: &[Mom], e0: PEnd, e1: PEnd) -> Option<Vec<Seg>> {
    let mut memo = Tangents::default();
    let mut legs = match first_legs(ctx, rs, pre, e0, e1) {
        Some(l) => l,
        // the frames' runs reach into bends: fitted loose first, a frame then takes the place
        // of its leg if it agrees with the leg's straight
        None => framed_legs(ctx, rs, pre, e0, e1, &mut memo)?,
    };
    let ends = (e0, e1);
    let mut best: Option<(f64, Vec<Seg>)> = None;
    for round in 0..4 {
        let Some((poly, ts)) = solve(&mut legs, ends, ctx, &mut memo) else { break };
        let h0 = match e0 {
            PEnd::Frame(f) => f.heading,
            _ => heading_of(poly.xs.first().copied().unwrap_or(poly.pn) - poly.p0),
        };
        if let Some(ch) = emit(poly.p0, h0, &poly.xs, &ts, poly.pn) {
            let c = score(&ch, &ctx.samples, ctx);
            if best.as_ref().is_none_or(|b| c < b.0 - 1e-9) {
                best = Some((c, ch));
            }
        }
        if round == 3 || !refine(&mut legs, &poly, &ts, ctx) {
            break;
        }
    }
    best.map(|b| b.1)
}

/// The legs of the first polygon: the runs' lines, a frame's ray in place of the run it agrees
/// with.
fn first_legs(ctx: &Ctx, rs: &[(usize, usize)], pre: &[Mom], e0: PEnd, e1: PEnd) -> Option<Vec<Leg>> {
    let samples = &ctx.samples;
    let last = samples.len() - 1;
    let pins = (if let PEnd::Pin(p) = e0 { Some(p) } else { None }, if let PEnd::Pin(p) = e1 { Some(p) } else { None });
    let kind_of = |pp: (Option<V2>, Option<V2>)| match pp {
        (Some(p), _) | (None, Some(p)) => Kind::Pin(p),
        _ => Kind::Data,
    };
    let mut legs: Vec<Leg> = rs
        .iter()
        .enumerate()
        .map(|(i, &(lo, hi))| {
            let pp = (if lo == 0 { pins.0 } else { None }, if hi == last { pins.1 } else { None });
            let (p, d) = line_fit(samples, pre, lo, hi, pp);
            Leg { p, d, lo, hi, kind: kind_of(pp), id: i }
        })
        .collect();
    let framed = matches!(e0, PEnd::Frame(_)) || matches!(e1, PEnd::Frame(_));
    if legs.len() == 1 && framed && !matches!(e0, PEnd::Loose) && !matches!(e1, PEnd::Loose) {
        // one run between a frame and another fixed end: two tangents, one for each end
        let (lo, hi) = rs[0];
        if hi - lo < 2 {
            return None;
        }
        let mid = (lo + hi) / 2;
        let (pa, da) = line_fit(samples, pre, lo, mid, (pins.0, None));
        let (pb, db) = line_fit(samples, pre, mid, hi, (None, pins.1));
        legs = vec![Leg { p: pa, d: da, lo, hi: mid, kind: kind_of((pins.0, None)), id: 0 }, Leg { p: pb, d: db, lo: mid, hi, kind: kind_of((None, pins.1)), id: 1 }];
    }
    if let PEnd::Frame(f) = e0 {
        let l = &legs[0];
        if line_dev(samples, l.lo, l.hi, f.at, f.dir()) > ctx.tol || f.dir().dot(l.d) < 0.95 {
            return None;
        }
        legs[0] = Leg { p: f.at, d: f.dir(), kind: Kind::Frame, ..*l };
    }
    if let PEnd::Frame(f) = e1 {
        let n = legs.len();
        let l = &legs[n - 1];
        if line_dev(samples, l.lo, l.hi, f.at, f.dir()) > ctx.tol || f.dir().dot(l.d) < 0.95 {
            return None;
        }
        legs[n - 1] = Leg { p: f.at, d: f.dir(), kind: Kind::Frame, ..*l };
    }
    Some(legs)
}

/// The polygon of the legs and its arcs' tangent lengths, PIs turning the same way that crowd
/// each other merged into one.
fn solve(legs: &mut Vec<Leg>, ends: (PEnd, PEnd), ctx: &Ctx, memo: &mut Tangents) -> Option<(Poly, Vec<f64>)> {
    let samples = &ctx.samples;
    let mut rejected: Vec<usize> = Vec::new();
    let (poly, ts) = loop {
        let poly = polygon(legs, ends, samples)?;
        let m = poly.xs.len();
        let mut ts = Vec::with_capacity(m);
        let mut devs = Vec::with_capacity(m);
        for k in 0..m {
            let (prev, x, next) = around(&poly, k);
            let (t, d) = memo.get(ctx, legs[k].mid(), legs[k + 1].mid(), prev, x, next);
            ts.push(t);
            devs.push(d);
        }
        // the worst pair of same-hand PIs crowding each other
        let mut cand: Option<(usize, f64)> = None;
        for k in 0..m.saturating_sub(1) {
            let mid = &legs[k + 1];
            if !mid.removable() || rejected.contains(&mid.id) {
                continue;
            }
            let (prev, x, next) = around(&poly, k);
            let d0 = deflection(prev, x, next);
            let (_, x1, next1) = around(&poly, k + 1);
            let d1 = deflection(x, x1, next1);
            if d0 * d1 <= 0.0 || (d0 + d1).abs() > 170.0 {
                continue;
            }
            let l = (x1 - x).length();
            let left = l - ts[k] - ts[k + 1];
            let badness = -left / l.max(1e-9);
            if cand.is_none_or(|c| badness > c.1) {
                cand = Some((k, badness));
            }
        }
        let Some((k, _)) = cand else { break (poly, ts) };
        // try one PI for both
        let mut trial = legs.clone();
        let id = legs[k + 1].id;
        remove_leg(&mut trial, k + 1);
        let ok = polygon(&mut trial, ends, samples).filter(|p2| p2.xs.len() + 1 == m).is_some_and(|p2| {
            let (prev, x, next) = around(&p2, k);
            let (_, d) = memo.get(ctx, trial[k].mid(), trial[k + 1].mid(), prev, x, next);
            d <= ctx.tol.max(devs[k]).max(devs[k + 1]) + 1e-9
        });
        if ok {
            *legs = trial;
        } else {
            rejected.push(id);
        }
    };
    let ts = settle(&poly, ts, ctx.fit);
    Some((poly, ts))
}

/// The least-squares line of some points (through `pin` when given), oriented along `along`.
fn fit_points(pts: &[V2], pin: Option<V2>, along: V2) -> (V2, V2) {
    let m = pts.iter().fold(Mom::default(), |m, p| m.plus(Mom::of(*p)));
    let (c, d) = fit_mom(m, pin);
    let d = d.unwrap_or(along);
    (c, if d.dot(along) < 0.0 { -d } else { d })
}

/// The legs for frames at the ends where the frames' runs did not agree with them: the runs
/// fitted loose, refined, and then each frame put in place of its end leg if the leg's
/// straight samples follow the frame's ray.
fn framed_legs(ctx: &Ctx, rs: &[(usize, usize)], pre: &[Mom], e0: PEnd, e1: PEnd, memo: &mut Tangents) -> Option<Vec<Leg>> {
    let loose = |e: PEnd| if let PEnd::Frame(_) = e { PEnd::Loose } else { e };
    let ends = (loose(e0), loose(e1));
    let mut legs = first_legs(ctx, rs, pre, ends.0, ends.1)?;
    let (poly, ts) = solve(&mut legs, ends, ctx, memo)?;
    refine(&mut legs, &poly, &ts, ctx);
    let (poly, ts) = solve(&mut legs, ends, ctx, memo)?;
    let sel = straight_samples(&legs, &poly, &ts, ctx);
    let n = legs.len();
    if n < 2 {
        return None;
    }
    let fits = |v: &[V2], f: Frame| v.len() >= 2 && v.iter().all(|q| (*q - f.at).perp_dot(f.dir()).abs() <= ctx.tol);
    if let PEnd::Frame(f) = e0 {
        if !fits(&sel[0], f) || f.dir().dot(legs[0].d) < 0.95 {
            return None;
        }
        legs[0] = Leg { p: f.at, d: f.dir(), kind: Kind::Frame, ..legs[0] };
    }
    if let PEnd::Frame(f) = e1 {
        if !fits(&sel[n - 1], f) || f.dir().dot(legs[n - 1].d) < 0.95 {
            return None;
        }
        legs[n - 1] = Leg { p: f.at, d: f.dir(), kind: Kind::Frame, ..legs[n - 1] };
    }
    Some(legs)
}

/// For each leg, the samples along its straight (between the arcs at its ends).
fn straight_samples(legs: &[Leg], poly: &Poly, ts: &[f64], ctx: &Ctx) -> Vec<Vec<V2>> {
    let samples = &ctx.samples;
    let last = samples.len() - 1;
    let n = legs.len();
    let mut pts = vec![poly.p0];
    pts.extend_from_slice(&poly.xs);
    pts.push(poly.pn);
    let mut sel: Vec<Vec<V2>> = Vec::with_capacity(n);
    for j in 0..n {
        let d = legs[j].d;
        let a = pts[j] + d * if j > 0 { ts[j - 1] } else { 0.0 };
        let b = pts[j + 1] - d * if j + 1 < n { ts[j] } else { 0.0 };
        let len = (b - a).dot(d);
        let lo = if j > 0 { legs[j - 1].mid() } else { 0 };
        let hi = if j + 1 < n { legs[j + 1].mid() } else { last };
        let mut v = Vec::new();
        for q in &samples[lo..=hi] {
            let s = (*q - a).dot(d);
            if s >= 0.0 && s <= len && (*q - a).perp_dot(d).abs() <= 2.0 * ctx.tol {
                v.push(*q);
            }
        }
        sel.push(v);
    }
    sel
}

/// The legs refitted to the samples along their straights only (not the bends' samples that
/// the first cut gave them), and neighbouring legs that now run on one line merged. Whether
/// anything changed.
fn refine(legs: &mut Vec<Leg>, poly: &Poly, ts: &[f64], ctx: &Ctx) -> bool {
    let sel = straight_samples(legs, poly, ts, ctx);
    let n = legs.len();
    let span = |v: &[V2], d: V2| v.iter().map(|q| q.dot(d)).fold(f64::NEG_INFINITY, f64::max) - v.iter().map(|q| q.dot(d)).fold(f64::INFINITY, f64::min);
    let dev = |v: &[V2], p: V2, d: V2| v.iter().map(|q| (*q - p).perp_dot(d).abs()).fold(0.0, f64::max);
    let mut changed = false;
    for j in 0..n {
        let l = legs[j];
        let pin = match l.kind {
            Kind::Frame => continue,
            Kind::Pin(p) => Some(p),
            Kind::Data => None,
        };
        if sel[j].len() < 4 || span(&sel[j], l.d) < ctx.fit.min_piece.max(3.0) {
            continue;
        }
        let (p, d) = fit_points(&sel[j], pin, l.d);
        if d.dot(l.d) < 0.9 {
            continue;
        }
        if (d - l.d).length() > 1e-6 || (p - l.p).perp_dot(l.d).abs() > 1e-4 {
            legs[j].p = p;
            legs[j].d = d;
            changed = true;
        }
    }
    // neighbours on one line: one leg
    for j in 0..n.saturating_sub(1) {
        let (a, b) = (legs[j], legs[j + 1]);
        if a.d.dot(b.d) < 8f64.to_radians().cos() || (!a.removable() && !b.removable()) {
            continue;
        }
        let mut u = sel[j].clone();
        u.extend_from_slice(&sel[j + 1]);
        if u.len() < 2 {
            continue;
        }
        let keep = if !a.removable() { Some(j) } else if !b.removable() { Some(j + 1) } else { None };
        match keep {
            Some(k) => {
                let l = legs[k];
                let (p, d) = match l.kind {
                    Kind::Pin(pin) => fit_points(&u, Some(pin), l.d),
                    _ => (l.p, l.d),
                };
                if dev(&u, p, d) <= ctx.tol {
                    legs[k].p = p;
                    legs[k].d = d;
                    remove_leg(legs, if k == j { j + 1 } else { j });
                    return true;
                }
            }
            None => {
                let (p, d) = fit_points(&u, None, a.d);
                if dev(&u, p, d) <= ctx.tol {
                    let hi = legs[j + 1].hi;
                    legs[j] = Leg { p, d, hi, ..a };
                    legs.remove(j + 1);
                    return true;
                }
            }
        }
    }
    changed
}

/// The tangent lengths made to fit their legs (arcs that would overlap shrunk), then grown to
/// eat scraps of straight and arcs shorter than a piece where there is room.
fn settle(poly: &Poly, mut ts: Vec<f64>, fit: Fit) -> Vec<f64> {
    let m = ts.len();
    if m == 0 {
        return ts;
    }
    let mut pts = vec![poly.p0];
    pts.extend_from_slice(&poly.xs);
    pts.push(poly.pn);
    let lens: Vec<f64> = pts.windows(2).map(|w| (w[1] - w[0]).length()).collect();
    let tan: Vec<f64> = (0..m).map(|k| (deflection(pts[k], pts[k + 1], pts[k + 2]).to_radians().abs() / 2.0).tan()).collect();
    // leg j runs from pts[j] to pts[j+1]: PI j-1 (if any) at its start, PI j at its end
    let shrink = |ts: &mut Vec<f64>| {
        for j in 0..=m {
            let a = if j > 0 { ts[j - 1] } else { 0.0 };
            let b = if j < m { ts[j] } else { 0.0 };
            let l = lens[j] * (1.0 - 1e-12);
            if a + b > l {
                let f = l / (a + b);
                if j > 0 {
                    ts[j - 1] *= f;
                }
                if j < m {
                    ts[j] *= f;
                }
            }
        }
    };
    shrink(&mut ts);
    let slack = |ts: &Vec<f64>, j: usize| lens[j] - if j > 0 { ts[j - 1] } else { 0.0 } - if j < m { ts[j] } else { 0.0 };
    // arcs shorter than a piece: grown where both legs have room
    for k in 0..m {
        if tan[k] < 1e-9 {
            continue;
        }
        let len = |t: f64| t / tan[k] * 2.0 * tan[k].atan();
        if len(ts[k]) < fit.min_piece {
            let want = fit.min_piece * tan[k] / (2.0 * tan[k].atan());
            let room = slack(&ts, k).min(slack(&ts, k + 1));
            ts[k] += (want - ts[k]).min(room).max(0.0);
        }
    }
    // scraps of straight: eaten by the arcs on either side
    for j in 0..=m {
        let s = slack(&ts, j);
        if s <= 1e-9 || s >= fit.min_piece {
            continue;
        }
        // room each neighbouring PI has on its other leg
        let ra = if j > 0 { slack(&ts, j - 1).max(0.0) } else { 0.0 };
        let rb = if j < m { slack(&ts, j + 1).max(0.0) } else { 0.0 };
        let (ga, gb) = match (j > 0, j < m) {
            (true, true) => {
                let ga = (s / 2.0).min(ra);
                let gb = (s - ga).min(rb);
                let ga = (s - gb).min(ra);
                (ga, gb)
            }
            (true, false) => (s.min(ra), 0.0),
            (false, true) => (0.0, s.min(rb)),
            _ => (0.0, 0.0),
        };
        if ga + gb >= s - 1e-9 {
            if j > 0 {
                ts[j - 1] += ga;
            }
            if j < m {
                ts[j] += gb;
            }
        }
    }
    shrink(&mut ts);
    ts
}

// ---------------------------------------------------------------------------------------------
// fitting with frames

/// Candidate chains fitted to the data between the two ends.
fn fitted(ctx: &Ctx, ends: (End, End)) -> Vec<Vec<Seg>> {
    let samples = &ctx.samples;
    let pre = prefix(samples);
    let pins = (if let End::Point(p) = ends.0 { Some(p) } else { None }, if let End::Point(p) = ends.1 { Some(p) } else { None });
    // free ends keep OSM's points: the data must reach them
    let rs = runs(samples, &pre, pins, ctx.tol);
    let mut out = Vec::new();
    let opts = |e: End| -> Vec<(PEnd, Option<Frame>)> {
        match e {
            End::Point(p) => vec![(PEnd::Pin(p), None)],
            End::Frame(f) => vec![(PEnd::Frame(f), None), (PEnd::Loose, Some(f))],
        }
    };
    for (e0, j0) in opts(ends.0) {
        for (e1, j1) in opts(ends.1) {
            let Some(mut ch) = tangent_chain(ctx, &rs, &pre, e0, e1) else { continue };
            if ch.is_empty() {
                continue;
            }
            let mut keep = 0.0;
            if let Some(f) = j0 {
                let Some((c, k)) = attach(f, &ch, ctx, 0.0) else { continue };
                ch = c;
                keep = k;
            }
            if let Some(f) = j1 {
                let Some((c, _)) = attach(f.reversed(), &reverse(&ch), ctx, keep) else { continue };
                ch = reverse(&c);
                if let End::Frame(a) = ends.0 {
                    if let Some(g) = ch.first_mut() {
                        g.start = a.at;
                        g.heading = a.heading;
                    }
                    rechain(&mut ch);
                }
            }
            out.push(ch);
        }
    }
    out
}

/// Frame `f` joined onto the chain: the gentlest connector from `f` to a point of the chain
/// (somewhere along its first stretch, not within `keep` metres of its far end), then the rest
/// of the chain.
fn attach(f: Frame, chain: &[Seg], ctx: &Ctx, keep: f64) -> Option<(Vec<Seg>, f64)> {
    let total = geom::chain_length(chain);
    let fit = ctx.fit;
    let reach = (total - keep - fit.min_piece).min((total * 0.6).max(total - keep - 2.0 * fit.min_piece)).min((6.0 * fit.min_radius).max(60.0)).max(0.0);
    // the samples' stations along the chain (only those near its start matter), at most ~48
    let pick = (ctx.samples.len() / 48).max(1);
    let near: Vec<(V2, f64)> = ctx.samples.iter().step_by(pick).map(|p| (*p, near_chain(chain, *p).1)).filter(|x| x.1 <= reach + 1e-6).collect();
    let try_at = |s: f64, best: &mut Option<(f64, f64, Vec<Seg>)>| {
        let g = geom::chain_at(chain, s);
        let mut extra = 0.002 * s;
        // a scrap of the piece cut
        let mut acc = 0.0;
        for p in chain {
            if acc + p.length > s + 1e-9 {
                let r = acc + p.length - s;
                if r < fit.min_piece && total - s > fit.min_piece {
                    extra += 1.0 - r / fit.min_piece;
                }
                break;
            }
            acc += p.length;
        }
        let region: Vec<V2> = near.iter().filter(|x| x.1 <= s + 1e-6).map(|x| x.0).collect();
        for k in connectors(f, g, ctx, false) {
            let c = score(&k, &region, ctx) + extra;
            if best.as_ref().is_none_or(|b| c < b.0) {
                *best = Some((c, s, k));
            }
        }
    };
    let mut best: Option<(f64, f64, Vec<Seg>)> = None;
    // coarse: the joints and an even spread; then finer round the best
    let mut cands: Vec<f64> = Vec::new();
    let mut acc = 0.0;
    for g in chain {
        if acc <= reach {
            cands.push(acc);
        }
        acc += g.length;
    }
    let n = 16;
    let step = (reach / n as f64).max(0.5);
    let mut k = 1.0;
    while k * step <= reach + 1e-9 {
        cands.push(k * step);
        k += 1.0;
    }
    cands.sort_by(f64::total_cmp);
    cands.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
    for s in cands {
        try_at(s, &mut best);
    }
    let s0 = best.as_ref()?.1;
    for f in [-0.6, -0.4, -0.2, 0.2, 0.4, 0.6] {
        let s = s0 + f * step;
        if s > 0.0 && s <= reach {
            try_at(s, &mut best);
        }
    }
    let (_, s, k) = best?;
    let klen = geom::chain_length(&k);
    let mut ch = k;
    ch.extend(chain_from(chain, s));
    if let Some(h) = ch.first_mut() {
        h.start = f.at;
        h.heading = f.heading;
    }
    rechain(&mut ch);
    Some((ch, klen))
}
