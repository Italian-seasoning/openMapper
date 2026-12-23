//! Stage D — junctions. At every street node where three or more streets meet (and at every
//! roundabout), a junction is laid out *before* any road is fitted: where each street's arm
//! leaves it (heading, sideways shift), how far out its end lies (the reach: past the corners'
//! kerb fillets, the crosswalk and the stop line, so no two arms' roadways or sidewalks
//! overlap), the corner radii, who has priority, lights, crosswalks. Junctions whose arms
//! would reach each other along a short street are made one (a complex junction).
//! A node of two streets (a bend, a change of cross-section) is not a junction: the two
//! streets are joined end to end there.
//!
//! The roads are then fitted *to* these arms (stage E): each street runs exactly from one
//! arm's end to the other's, tangent to both.
//!
//! The reach is worked out with the very construction the app's junction object uses
//! (`src/cjunction/geom.rs`, `Junction::plan()`: the kerb lines filleted round each corner,
//! a roundabout's corners onto its ring, the markings past them, the lanes' layout and its
//! taper), mirrored here in [`cj`], so the object built from an [`Arm`] never needs to be
//! longer than the reach given (the street fitted to the arm's end stays where it is).
//!
//! Owner: the junction agent. See `docs/roadnet.md` for the contract.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geom::{self, Bbox, Frame, V2};
use crate::input::{Input, Region};
use crate::section::{Markings, Median, Section, Side, Surface};
use crate::streets::{Merge, StreetNet};
use crate::topo::Kind;

/// How a junction is ruled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Control {
    /// Nobody has priority (right before left): small streets of a kind.
    #[default]
    Uncontrolled,
    /// The major arms (see [`Arm::major`]) go first; the others give way.
    Priority,
    Lights,
    /// A roundabout: traffic on the ring goes first.
    Roundabout,
}

/// What an arm gets beyond the road's own lanes (the app's `cjunction::template::ArmKit`,
/// and a roundabout's `ring_arm`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ArmKit {
    /// The road's lanes as they are.
    #[default]
    Plain,
    /// A lane more by the middle for turning across (`template::pocket_lanes(profile, 3.0)`;
    /// hold 25 m and taper 20 m, or 10 and 10 when [`Arm::kit_short`]).
    Pocket,
    /// The ways in and out parted round a refuge island, the crossing through it
    /// (`template::split_lanes(profile, 2.0)`; hold 6, taper 14, or 2 and 8 short).
    Refuge,
    /// A roundabout's arm: its ways in and out parted round a splitter island
    /// (`template::ring_arm`: `split_lanes(profile, ring.splitter)`, hold 2, taper
    /// `(ring.radius × 0.6).clamp(8, 16)`).
    Splitter,
}

/// One street's arm of a junction.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Arm {
    /// The street, and which of its ends is at this junction.
    pub street: usize,
    pub at_end: bool,
    /// The heading out of the junction along the arm.
    pub heading: f64,
    /// The arm's middle line runs this far right of the centre (m) (roads that do not all
    /// meet at one point; a divided road's arm has its axis on the median's middle).
    pub shift: f64,
    /// From the centre to the arm's end (m), along `heading`: where the street begins.
    pub reach: f64,
    /// The kerb radius round the corner from this arm to the next one clockwise (m).
    pub corner: f64,
    pub crosswalk: bool,
    pub stop_line: bool,
    /// One of the major road's arms (priority junctions).
    pub major: bool,
    /// The street's cross-section seen looking out along the arm (left/right as seen
    /// from the junction).
    pub section: Section,
    /// The arm's lane layout by the stop line (see [`ArmKit`]).
    #[serde(default)]
    pub kit: ArmKit,
    /// The kit made as short as it goes (`template::arm_kit(.., short = true, ..)`).
    #[serde(default)]
    pub kit_short: bool,
    /// A slip lane of this width (m) cut off by an island round the corner after this arm
    /// (cjunction's `Arm::slip`; the corner is then [`Arm::corner`] round the slip lane).
    #[serde(default)]
    pub slip: Option<f64>,
    /// The street node the arm leaves from (a complex junction's arms leave from several).
    #[serde(default)]
    pub node: usize,
    /// The least reach the junction object's own plan needs for this arm (m): `reach` is
    /// at least this (+ 1 m), and more where the arm's band must clear the others'.
    #[serde(default)]
    pub need: f64,
}

impl Arm {
    /// Where the street starts and which way it runs from there (out of the junction).
    pub fn end_frame(&self, centre: V2) -> Frame {
        let f = Frame::new(centre, self.heading);
        Frame::new(f.local(self.reach, self.shift), self.heading)
    }

    /// A point of the arm relative to the junction's centre: `t` out along it, `x` across
    /// (right of its middle line).
    pub fn at(&self, t: f64, x: f64) -> V2 {
        geom::dir(self.heading) * t + geom::right(self.heading) * (self.shift + x)
    }
}

/// A roundabout's ring as the junction object builds it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RingLayout {
    /// The outer kerb's radius (m).
    pub radius: f64,
    /// The ring's roadway, outer kerb to island (m), and its lanes.
    pub width: f64,
    pub lanes: u8,
    /// The kerb radius from an arm onto the ring (m).
    pub flare: f64,
    /// Splitter islands between each arm's ways in and out (m wide at the ring; 0 none).
    pub splitter: f64,
    /// The middle island is grass (else paved).
    pub grass_island: bool,
    /// A mini roundabout: its middle island and arm islands only painted on the road.
    #[serde(default)]
    pub flat: bool,
    /// A band round the middle island long vehicles may drive over (m; 0 none).
    #[serde(default)]
    pub apron: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum JunctionKind {
    /// Three or more streets meeting in the open.
    #[default]
    Plain,
    /// Several model nodes made one (two junctions too close to be apart, a divided road's
    /// crossing).
    Complex,
    Roundabout,
    MiniRoundabout,
    /// A slip road merging into or diverging from a main road.
    Merge,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Junction {
    pub centre: V2,
    /// The street nodes it stands for.
    pub nodes: Vec<usize>,
    /// Clockwise by heading, starting from the one nearest north.
    pub arms: Vec<Arm>,
    pub kind: JunctionKind,
    pub control: Control,
    pub ring: Option<RingLayout>,
    /// The paved area (roadway and corner sidewalks) as a ring, for keeping things off it.
    pub outline: Vec<V2>,
}

/// Where a street's end lies.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum EndAt {
    /// At arm `arm` of junction `junction`: the street starts at that arm's end frame.
    Junction { junction: usize, arm: usize },
    /// Joined end to end with another street at a node of two (the two meet there, tangent).
    Joined { street: usize, at_end: bool },
    /// A dead end (the street just stops: a turning space may be made by the app).
    DeadEnd,
    /// It runs off the map.
    MapEdge,
}

/// The junctions, and for every street where each of its ends is: `ends[street] = [from, to]`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Layout {
    pub junctions: Vec<Junction>,
    pub ends: Vec<[EndAt; 2]>,
    /// Streets taken out because they lie inside a merged junction (a complex junction's inner
    /// pieces).
    pub absorbed: Vec<usize>,
    /// What did not go as it should, for the notes.
    pub notes: Vec<String>,
}

/// The crossing's width along the road (cjunction's `Junction::crosswalk_width` default).
pub const CROSSWALK_W: f64 = 3.0;
/// cjunction's least angle between neighbouring arms of a junction in the open (degrees).
pub const MIN_GAP: f64 = 20.0;
/// What the arms are spread to at least (a little over [`MIN_GAP`]).
const SPREAD_GAP: f64 = 21.0;
/// The most an arm may point off its street's own way at the arm's end (deg).
const MAX_ARM_TURN: f64 = 25.0;
/// Past this far off its street's line (beyond half its roadway, m) an arm's end is aimed
/// back at the street.
const MAX_ARM_OFF: f64 = 10.0;
/// The smallest a junction's corners are scaled to (an 8 m corner to 1 m).
const MIN_SCALE: f64 = 0.125;
/// No street between two junctions made one (they just lie on each other).
const NO_STREET: usize = usize::MAX;
/// Past the plan's need, every arm's reach is this much longer (m).
const REACH_MARGIN: f64 = 1.0;
/// Two junctions closer along a street than their reaches + this are made one (m).
const CLUSTER_GAP: f64 = 6.0;
/// Streets leaving two nodes closer than this (degrees) in heading run side by side.
const SIDE_BY_SIDE: f64 = 15.0;
/// Two arms closer than this (degrees) part as a fork: side by side, a short gore between.
const FORK_GAP: f64 = 32.0;
/// How far out (m) a fork's two kerbs meet at its gore.
const FORK_NOSE: f64 = 2.0;
/// How far (m) a fork's arm moves over at most.
const FORK_MOVE: f64 = 6.0;
/// How much of its street's length an arm moved over for a fork takes to come back to the
/// street's own line (the rest stays the street's).
const FORK_LEN: f64 = 0.25;
/// Arms nearly in line whose kerbs would meet further out than this (m) come nearer in line.
const KERB_FAR: f64 = 50.0;
/// How far off its node (per metre of its street) such an arm comes at most.
const KERB_BEND: f64 = 0.15;
/// Clusters no wider than this (m).
const MAX_CLUSTER: f64 = 70.0;
/// Bands of neighbouring arms clear each other by this (m).
const BAND_CLEAR: f64 = 0.2;

/// Lay out every junction: see `docs/roadnet.md`, stage D.
pub fn layout(net: &StreetNet, sections: &[Section], input: &Input) -> Layout {
    Designer::new(net, sections, input).run()
}

// ------------------------------------------------------------------------------------------
// The mirror of the app's junction plan (src/cjunction/geom.rs).
// ------------------------------------------------------------------------------------------

/// A faithful copy of the parts of `cjunction::geom::Junction::plan()` that decide how far
/// each arm must reach: the lanes at the stop line (`layout`), the corners (`bend`, `fillet`,
/// `ring_bend`), the markings past them. All in the junction's frame (centre at the origin).
pub mod cj {
    use crate::geom::{self, Seg, V2};

    pub const GAP: f64 = 0.5;
    pub const STOP_W: f64 = 0.3;
    const STRAIGHT: f64 = 8.0;
    const HOLD: f64 = 15.0;
    const ISLAND_MARGIN: f64 = 0.3;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Way {
        In,
        Out,
    }

    /// A car lane across the arm (`x` right of its middle line).
    #[derive(Clone, Copy, Debug)]
    pub struct Lane {
        pub x: f64,
        pub width: f64,
        pub way: Way,
    }

    /// An arm as the junction object has it.
    #[derive(Clone, Debug)]
    pub struct CArm {
        pub heading: f64,
        pub shift: f64,
        /// The kerb lines right of the middle (`left` < 0 < `right`).
        pub left: f64,
        pub right: f64,
        /// Footways past the kerbs.
        pub walk: (f64, f64),
        /// The road's own car lanes.
        pub mouth: Vec<Lane>,
        /// The lanes at the stop line (empty: the road's own).
        pub gate: Vec<Lane>,
        pub hold: Option<f64>,
        pub taper: Option<f64>,
        pub corner: f64,
        pub slip: Option<f64>,
        pub crosswalk: bool,
        pub stop_line: bool,
    }

    impl CArm {
        pub fn dir(&self) -> V2 {
            geom::dir(self.heading)
        }
        pub fn right_v(&self) -> V2 {
            geom::right(self.heading)
        }
        pub fn at(&self, t: f64, x: f64) -> V2 {
            self.dir() * t + self.right_v() * (self.shift + x)
        }
    }

    #[derive(Clone, Copy, Debug)]
    pub struct CRing {
        pub radius: f64,
        pub flare: f64,
    }

    /// A corner's bend: where it leaves each arm's kerb line and its points.
    #[derive(Clone, Debug, Default)]
    pub struct Bend {
        pub ta: f64,
        pub tb: f64,
        pub pts: Vec<V2>,
        /// The kerbs run on into each other (no round corner).
        pub straight: bool,
        /// A round corner's centre and radius.
        pub centre: Option<V2>,
        pub radius: f64,
    }

    /// What the plan makes of one arm.
    #[derive(Clone, Debug, Default)]
    pub struct ArmNeed {
        pub need: f64,
        pub corner_t: (f64, f64),
        pub gate_kerb: (f64, f64),
        pub crosswalk: Option<(f64, f64)>,
        pub stop: Option<(f64, f64)>,
        /// The stop line's lane layout holds out to `zone`, then turns into the road's over
        /// `taper`.
        pub zone: f64,
        pub taper: f64,
    }

    #[derive(Clone, Debug, Default)]
    pub struct Plan {
        pub arms: Vec<ArmNeed>,
        /// Corner k: arm k to arm k + 1.
        pub bends: Vec<Bend>,
        pub problems: Vec<String>,
    }

    fn cross(p: V2, d: V2, q: V2, e: V2) -> Option<(f64, f64)> {
        geom::line_cross(p, d, q, e)
    }

    fn fillet(pa: V2, da: V2, pb: V2, db: V2, r: f64, delta: f64) -> Option<(f64, f64, Option<Seg>)> {
        if delta.abs() < STRAIGHT {
            return None;
        }
        let (a, b) = cross(pa, da, pb, db)?;
        let tau = r * (delta.abs().to_radians() / 2.0).tan();
        let arc = (r > 0.02).then(|| Seg { start: pa + da * (a + tau), heading: geom::heading_of(-da), length: r * delta.abs().to_radians(), radius: if delta > 0.0 { r } else { -r } });
        Some((a + tau, b + tau, arc))
    }

    /// The deflection (degrees, + right) from running in along `a` to running out along `b`.
    pub fn deflection(a: f64, b: f64) -> f64 {
        geom::wrap180(b - a - 180.0)
    }

    /// The bend between arm `a` (its right kerb `ra`) and arm `b` (its left kerb `lb`).
    pub fn bend(a: &CArm, ra: f64, b: &CArm, lb: f64) -> Bend {
        let delta = deflection(a.heading, b.heading);
        let (da, db) = (a.dir(), b.dir());
        let (ka, kb) = (a.at(0.0, ra), b.at(0.0, lb));
        let r = a.corner.max(0.0);
        match fillet(ka, da, kb, db, r, delta) {
            Some((ta, tb, arc)) if ta.max(tb) < 150.0 => {
                let pts = match &arc {
                    Some(s) => {
                        let n = ((delta.abs() / 6.0).ceil() as usize).clamp(2, 40);
                        (0..=n).map(|i| s.point(s.length * i as f64 / n as f64)).collect()
                    }
                    None => vec![a.at(ta, ra)],
                };
                let centre = arc.map(|s| s.start + geom::right(s.heading) * s.radius);
                Bend { ta, tb, pts, straight: false, centre, radius: r }
            }
            _ => {
                let inward = -a.right_v();
                let step = (kb - ka).dot(inward);
                if step.abs() < 0.02 {
                    let ta = (kb - ka).dot(da) / 2.0;
                    let p = a.at(ta, ra);
                    let tb = (p - kb).dot(db);
                    return Bend { ta, tb, pts: vec![p], straight: true, ..Default::default() };
                }
                let slant = (step.abs() * 4.0).clamp(1.0, 15.0);
                let (ta, tb) = if step > 0.0 { ((kb + db * 0.5 - ka).dot(da), 0.5 + slant) } else { (0.5 + slant, (ka + da * 0.5 - kb).dot(db)) };
                let (p, q) = (a.at(ta, ra), b.at(tb, lb));
                let m = ((q - p).length().ceil() as usize).max(1);
                Bend { ta, tb, pts: (0..=m).map(|k| p + (q - p) * (k as f64 / m as f64)).collect(), straight: true, ..Default::default() }
            }
        }
    }

    fn arc_pts(c: V2, p: V2, q: V2) -> Vec<V2> {
        let r = (p - c).length();
        let (a0, a1) = ((p - c).y.atan2((p - c).x), (q - c).y.atan2((q - c).x));
        let mut d = a1 - a0;
        while d > std::f64::consts::PI {
            d -= std::f64::consts::TAU;
        }
        while d < -std::f64::consts::PI {
            d += std::f64::consts::TAU;
        }
        let n = ((d.abs() * r).ceil() as usize).clamp(2, 400);
        (0..=n)
            .map(|k| {
                let a = a0 + d * k as f64 / n as f64;
                c + V2::new(a.cos(), a.sin()) * r
            })
            .collect()
    }

    /// A roundabout's corner from arm `a` to arm `b` round the ring (None: none fits).
    pub fn ring_bend(a: &CArm, ra: f64, b: &CArm, lb: f64, ring: &CRing) -> Option<Bend> {
        let big = ring.radius;
        for f in [1.0, 0.7, 0.45, 0.25, 0.12] {
            let rf = (ring.flare * f).max(1.0);
            let leave = |arm: &CArm, edge: f64, side: f64| -> Option<(f64, V2, V2)> {
                let e = arm.shift + edge + side * rf;
                let s = (big + rf).powi(2) - e * e;
                (s > 0.0).then(|| {
                    let t = s.sqrt();
                    let c = arm.dir() * t + arm.right_v() * e;
                    (t, c, c * (big / (big + rf)))
                })
            };
            let (Some((ta, ca, pa)), Some((tb, cb, pb))) = (leave(a, ra, 1.0), leave(b, lb, -1.0)) else { continue };
            let (ha, hb) = (geom::heading_of(pa), geom::heading_of(pb));
            let sweep = geom::norm_deg(hb - ha);
            if (ca - cb).length() < 2.0 * rf - 1e-6 {
                continue;
            }
            if !(0.5..359.0).contains(&sweep) || sweep * big.to_radians() < 0.5 {
                continue;
            }
            let mut pts = arc_pts(ca, a.at(ta, ra), pa);
            let n = ((sweep.to_radians() * big).ceil() as usize).clamp(2, 2000);
            pts.extend((1..n).map(|k| geom::dir(ha + sweep * k as f64 / n as f64) * big));
            pts.extend(arc_pts(cb, pb, b.at(tb, lb)));
            return Some(Bend { ta, tb, pts, straight: false, centre: None, radius: rf });
        }
        None
    }

    /// The lanes at the stop line: (the kerbs there, the taper, whether they differ from
    /// the road's own) — cjunction's `Junction::layout`.
    pub fn lanes(a: &CArm) -> ((f64, f64), f64, bool) {
        let mut mouth = a.mouth.clone();
        mouth.sort_by(|p, q| p.x.total_cmp(&q.x));
        let gate: Vec<Lane> = if a.gate.is_empty() { mouth.clone() } else { a.gate.clone() };
        let mut pairs: Vec<(usize, usize)> = Vec::new();
        for (g, gl) in gate.iter().enumerate() {
            let near = mouth.iter().enumerate().filter(|(_, m)| m.way == gl.way).min_by(|p, q| (p.1.x - gl.x).abs().total_cmp(&(q.1.x - gl.x).abs()));
            if let Some((m, _)) = near {
                pairs.push((g, m));
            }
        }
        for (m, ml) in mouth.iter().enumerate() {
            if pairs.iter().any(|p| p.1 == m) {
                continue;
            }
            let near = gate.iter().enumerate().filter(|(_, g)| g.way == ml.way).min_by(|p, q| (p.1.x - ml.x).abs().total_cmp(&(q.1.x - ml.x).abs()));
            if let Some((g, _)) = near {
                pairs.push((g, m));
            }
        }
        let lo = |v: &mut dyn Iterator<Item = f64>| v.fold(f64::INFINITY, f64::min);
        let hi = |v: &mut dyn Iterator<Item = f64>| v.fold(f64::NEG_INFINITY, f64::max);
        let (m_lo, m_hi) = (lo(&mut mouth.iter().map(|l| l.x - l.width / 2.0)), hi(&mut mouth.iter().map(|l| l.x + l.width / 2.0)));
        let (margin_l, margin_r) = if m_lo.is_finite() { ((m_lo - a.left).max(0.0), (a.right - m_hi).max(0.0)) } else { (0.3, 0.3) };
        let (g_lo, g_hi) = (lo(&mut gate.iter().map(|l| l.x - l.width / 2.0)), hi(&mut gate.iter().map(|l| l.x + l.width / 2.0)));
        let gate_kerb = if g_lo.is_finite() && !a.gate.is_empty() { ((g_lo - margin_l).min(-0.5), (g_hi + margin_r).max(0.5)) } else { (a.left, a.right) };
        let differs = (gate_kerb.0 - a.left).abs() > 0.01 || (gate_kerb.1 - a.right).abs() > 0.01 || pairs.iter().any(|(g, m)| (gate[*g].x - mouth[*m].x).abs() > 0.01) || gate.len() != mouth.len();
        let shift = (gate_kerb.0 - a.left).abs().max((gate_kerb.1 - a.right).abs()).max(pairs.iter().map(|(g, m)| (gate[*g].x - mouth[*m].x).abs()).fold(0.0, f64::max));
        let taper = a.taper.unwrap_or(if differs { (shift * 8.0).clamp(10.0, 40.0) } else { 0.0 }).max(if differs { 3.0 } else { 0.0 });
        (gate_kerb, taper, differs)
    }

    /// The plan's arms: how far each must reach at least, and the corners.
    pub fn plan(arms: &[CArm], ring: Option<&CRing>) -> Plan {
        let n = arms.len();
        let mut plan = Plan::default();
        if n < 2 {
            plan.problems.push("fewer than two arms".into());
            plan.arms = arms.iter().map(|_| ArmNeed { need: 1.0, ..Default::default() }).collect();
            return plan;
        }
        if ring.is_none() {
            let sharpest = (0..n).map(|i| geom::norm_deg(arms[(i + 1) % n].heading - arms[i].heading)).fold(360.0, f64::min);
            if sharpest < super::MIN_GAP - 1e-6 {
                plan.problems.push(format!("two arms {sharpest:.1}° apart"));
            }
        }
        let lp: Vec<((f64, f64), f64, bool)> = arms.iter().map(lanes).collect();
        plan.arms = lp.iter().map(|l| ArmNeed { gate_kerb: l.0, ..Default::default() }).collect();
        for k in 0..n {
            let j = (k + 1) % n;
            let (ra, lb) = (lp[k].0 .1, lp[j].0 .0);
            let b = match ring {
                Some(r) => ring_bend(&arms[k], ra, &arms[j], lb, r).unwrap_or_else(|| {
                    plan.problems.push(format!("arms {k} and {j} too close round the ring"));
                    bend(&arms[k], ra, &arms[j], lb)
                }),
                None => bend(&arms[k], ra, &arms[j], lb),
            };
            plan.arms[k].corner_t.1 = b.ta;
            plan.arms[j].corner_t.0 = b.tb;
            plan.bends.push(b);
        }
        let mark_from: Vec<f64> = (0..n)
            .map(|i| {
                let left = (i + n - 1) % n;
                let side = |k: usize, t: f64, on_a: bool| -> f64 {
                    if arms[k].slip.is_some() {
                        let (a, b) = (&arms[k], &arms[(k + 1) % n]);
                        let (ra, lb) = (lp[k].0 .1 + ISLAND_MARGIN, lp[(k + 1) % n].0 .0 - ISLAND_MARGIN);
                        if let Some((ta, tb)) = cross(a.at(0.0, ra), a.dir(), b.at(0.0, lb), b.dir()) {
                            return if on_a { ta } else { tb }.max(0.0) + 1.0;
                        }
                    }
                    t
                };
                if let Some(r) = ring {
                    let (l, rr) = lp[i].0;
                    let x = (arms[i].shift + l).abs().max((arms[i].shift + rr).abs());
                    return (r.radius * r.radius - x * x).max(0.0).sqrt() + 0.3;
                }
                side(i, plan.arms[i].corner_t.1, true).max(side(left, plan.arms[i].corner_t.0, false)).max(0.0)
            })
            .collect();
        for (i, arm) in arms.iter().enumerate() {
            let ap = &mut plan.arms[i];
            let need = ap.corner_t.0.max(ap.corner_t.1).max(0.0);
            let cw = super::CROSSWALK_W;
            let mut t = mark_from[i] + GAP;
            if ring.is_some() {
                ap.stop = arm.stop_line.then(|| {
                    let s0 = mark_from[i].max(0.0);
                    (s0, s0 + STOP_W)
                });
                let after = ap.stop.map(|s| s.1).unwrap_or(mark_from[i]) + 4.5;
                ap.crosswalk = arm.crosswalk.then(|| {
                    let c0 = after.max(0.0);
                    (c0, c0 + cw)
                });
            } else {
                ap.crosswalk = arm.crosswalk.then(|| {
                    let c0 = t.max(0.0);
                    t = t.max(c0 + cw + GAP);
                    (c0, c0 + cw)
                });
                ap.stop = arm.stop_line.then(|| {
                    let s0 = t.max(0.0);
                    (s0, s0 + STOP_W)
                });
            }
            let mut gate_t = match (ap.stop, ap.crosswalk) {
                (Some((s0, s1)), _) => (s0 + s1) / 2.0,
                (None, Some((_, c1))) => c1 + GAP,
                (None, None) => mark_from[i] + GAP,
            };
            let ins = arm.mouth.iter().filter(|l| l.way == Way::In).count();
            let outs = arm.mouth.iter().filter(|l| l.way == Way::Out).count();
            if ring.is_none() && ap.stop.is_none() && ap.crosswalk.is_none() && arm.right - arm.left >= 5.0 && ins == 0 && outs == 1 {
                gate_t = gate_t.max(8.0);
            }
            let marks = ap.crosswalk.map(|c| c.1).unwrap_or(0.0).max(ap.stop.map(|s| s.1).unwrap_or(0.0)).max(gate_t);
            let (_, taper, differs) = lp[i];
            let hold = arm.hold.unwrap_or(if differs { HOLD } else { 0.0 }).max(0.0);
            let zone = need.max(marks) + GAP + hold;
            ap.need = zone + taper + if taper > 0.0 { 2.0 } else { 0.0 };
            ap.zone = zone;
            ap.taper = taper;
        }
        plan
    }


    /// The `t`s a kerb along an arm is drawn through (cjunction's `ArmPlan::ts`).
    fn ts(zone: f64, taper: f64, from: f64, to: f64) -> Vec<f64> {
        let mut breaks = vec![from, to];
        for b in [zone, zone + taper] {
            if (b - from) * (b - to) < 0.0 {
                breaks.push(b);
            }
        }
        breaks.sort_by(|a, b| a.total_cmp(b));
        breaks.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
        let mut out = Vec::new();
        for w in breaks.windows(2) {
            let fine = w[0] >= zone - 1e-9 && w[1] <= zone + taper + 1e-9 && taper > 0.0;
            let step = if fine { 1.0 } else { 1.5 };
            let n = (((w[1] - w[0]) / step).ceil() as usize).clamp(1, 1000);
            for k in 0..n {
                out.push(w[0] + (w[1] - w[0]) * k as f64 / n as f64);
            }
        }
        out.push(*breaks.last().unwrap());
        if from > to {
            out.reverse();
        }
        out
    }

    /// The kerbs (left, right) at `t` out along an arm, the stop line's turning into the
    /// road's over the taper.
    fn kerb_at(a: &CArm, p: &ArmNeed, t: f64) -> (f64, f64) {
        let f = if p.taper < 1e-6 {
            if t > p.zone { 1.0 } else { 0.0 }
        } else {
            let u = ((t - p.zone) / p.taper).clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u)
        };
        (p.gate_kerb.0 + (a.left - p.gate_kerb.0) * f, p.gate_kerb.1 + (a.right - p.gate_kerb.1) * f)
    }

    /// The roadway's outline with the arms out to `reach` (cjunction's `Plan::roadway`).
    pub fn roadway(arms: &[CArm], plan: &Plan, reach: &[f64]) -> Vec<V2> {
        let n = arms.len();
        let mut out: Vec<V2> = Vec::new();
        for k in 0..n.min(plan.bends.len()) {
            let j = (k + 1) % n;
            let (a, b) = (&arms[k], &arms[j]);
            let (pa, pb) = (&plan.arms[k], &plan.arms[j]);
            let bend = &plan.bends[k];
            out.push(a.at(reach[k], a.left));
            let mut kerb: Vec<V2> = ts(pa.zone, pa.taper, reach[k], bend.ta).into_iter().map(|t| a.at(t, kerb_at(a, pa, t).1)).collect();
            kerb.extend(bend.pts.iter().copied().skip(1));
            let last = *kerb.last().unwrap();
            let side_b: Vec<V2> = ts(pb.zone, pb.taper, bend.tb, reach[j]).into_iter().map(|t| b.at(t, kerb_at(b, pb, t).0)).collect();
            if side_b.first().is_some_and(|p| (*p - last).length() < 1e-6) {
                kerb.extend(side_b.into_iter().skip(1));
            } else {
                kerb.extend(side_b);
            }
            out.extend(kerb[..kerb.len() - 1].iter().copied());
        }
        let mut ring: Vec<V2> = Vec::with_capacity(out.len());
        for p in out {
            if ring.last().map(|q| (*q - p).length() > 0.01).unwrap_or(true) {
                ring.push(p);
            }
        }
        while ring.len() > 1 && (ring[0] - *ring.last().unwrap()).length() <= 0.01 {
            ring.pop();
        }
        ring
    }

    /// Whether the roadway cuts into triangles as cjunction's `triangulate` cuts it (ears
    /// clipped; it fails on a ring crossing itself or one that will not clip).
    pub fn triangulates(ring: &[V2]) -> bool {
        let n = ring.len();
        if n < 3 || self_crosses(ring) {
            return false;
        }
        let mut idx: Vec<usize> = (0..n).collect();
        let area2: f64 = (0..n).map(|i| ring[i].perp_dot(ring[(i + 1) % n])).sum();
        if area2 < 0.0 {
            idx.reverse();
        }
        let inside = |p: V2, a: V2, b: V2, c: V2| (b - a).perp_dot(p - a) >= -1e-12 && (c - b).perp_dot(p - b) >= -1e-12 && (a - c).perp_dot(p - c) >= -1e-12;
        let mut guard = 0;
        while idx.len() > 3 {
            guard += 1;
            if guard > n * n + 10 {
                return false;
            }
            let m = idx.len();
            let mut cut = None;
            for i in 0..m {
                let (ia, ib, ic) = (idx[(i + m - 1) % m], idx[i], idx[(i + 1) % m]);
                let (a, b, c) = (ring[ia], ring[ib], ring[ic]);
                if (b - a).perp_dot(c - b) <= 1e-12 {
                    continue;
                }
                if idx.iter().any(|&k| k != ia && k != ib && k != ic && ring[k] != a && ring[k] != b && ring[k] != c && inside(ring[k], a, b, c)) {
                    continue;
                }
                cut = Some(i);
                break;
            }
            match cut {
                Some(i) => {
                    idx.remove(i);
                }
                None => {
                    let Some(i) = (0..m).find(|&i| {
                        let (a, b, c) = (ring[idx[(i + m - 1) % m]], ring[idx[i]], ring[idx[(i + 1) % m]]);
                        (b - a).perp_dot(c - b).abs() <= 1e-9
                    }) else {
                        return false;
                    };
                    idx.remove(i);
                }
            }
        }
        true
    }

    /// Whether two edges of a ring that are not neighbours cross (cjunction's).
    pub fn self_crosses(ring: &[V2]) -> bool {
        let n = ring.len();
        let seg = |a: V2, b: V2, c: V2, d: V2| {
            let (d1, d2) = ((b - a).perp_dot(c - a), (b - a).perp_dot(d - a));
            let (d3, d4) = ((d - c).perp_dot(a - c), (d - c).perp_dot(b - c));
            d1 * d2 < -1e-12 && d3 * d4 < -1e-12
        };
        // (only edges whose boxes meet, swept along x: the rings are long)
        let boxes: Vec<crate::geom::Bbox> = (0..n).map(|i| crate::geom::Bbox::of(&[ring[i], ring[(i + 1) % n]])).collect();
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|a, b| boxes[*a].min.x.total_cmp(&boxes[*b].min.x));
        for (oi, &i) in order.iter().enumerate() {
            for &j in &order[oi + 1..] {
                if boxes[j].min.x > boxes[i].max.x {
                    break;
                }
                let (lo, hi) = (i.min(j), i.max(j));
                if hi < lo + 2 || (lo == 0 && hi == n - 1) {
                    continue;
                }
                if boxes[lo].overlaps(&boxes[hi]) && seg(ring[lo], ring[(lo + 1) % n], ring[hi], ring[(hi + 1) % n]) {
                    return true;
                }
            }
        }
        false
    }

    /// Whether the island of a slip lane `w` wide round corner `k` has room (cjunction's
    /// `plan_islands`: more than a square metre between the lanes' margins, with a margin
    /// of our own).
    pub fn slip_fits(arms: &[CArm], plan: &Plan, k: usize, w: f64) -> bool {
        let n = arms.len();
        let j = (k + 1) % n;
        let (a, b) = (&arms[k], &arms[j]);
        let bend = &plan.bends[k];
        let Some(c) = bend.centre else { return false };
        if bend.pts.len() < 3 || bend.radius < 0.05 {
            return false;
        }
        let inner: Vec<V2> = bend.pts.iter().map(|p| c + (*p - c) * ((bend.radius + w) / bend.radius)).collect();
        let (ra, lb) = (plan.arms[k].gate_kerb.1 + ISLAND_MARGIN, plan.arms[j].gate_kerb.0 - ISLAND_MARGIN);
        let ok = |p: V2| p.dot(a.right_v()) - a.shift > ra + 0.2 && p.dot(b.right_v()) - b.shift < lb - 0.2;
        let mut ring: Vec<V2> = inner.into_iter().filter(|p| ok(*p)).collect();
        let Some((t, _)) = cross(a.at(0.0, ra), a.dir(), b.at(0.0, lb), b.dir()) else { return false };
        ring.push(a.at(t, ra));
        ring.len() >= 3 && crate::geom::area2(&ring).abs() / 2.0 > 3.0
    }

    /// `template::pocket_lanes(profile, width, left_hand)`.
    pub fn pocket_lanes(mouth: &[Lane], width: f64) -> Vec<Lane> {
        let ins: Vec<&Lane> = mouth.iter().filter(|l| l.way == Way::In).collect();
        let outs: Vec<&Lane> = mouth.iter().filter(|l| l.way == Way::Out).collect();
        if ins.is_empty() || outs.is_empty() {
            return Vec::new();
        }
        let mean = |v: &[&Lane]| v.iter().map(|l| l.x).sum::<f64>() / v.len() as f64;
        let side = if mean(&ins) < mean(&outs) { -1.0 } else { 1.0 };
        let inner_in = ins.iter().map(|l| l.x * side - l.width / 2.0).fold(f64::INFINITY, f64::min);
        let inner_out = outs.iter().map(|l| -l.x * side - l.width / 2.0).fold(f64::INFINITY, f64::min);
        let mid = side * (inner_in - inner_out) / 2.0;
        let mut out = vec![Lane { x: mid + side * (width / 2.0), width, way: Way::In }];
        let mut edge = width;
        let mut order = ins.clone();
        order.sort_by(|a, b| (a.x * side).total_cmp(&(b.x * side)));
        for l in order {
            let w = l.width.max(3.0);
            out.push(Lane { x: mid + side * (edge + w / 2.0), width: w, way: Way::In });
            edge += w;
        }
        for l in outs {
            out.push(Lane { x: l.x, width: l.width.max(3.0), way: Way::Out });
        }
        out.sort_by(|a, b| a.x.total_cmp(&b.x));
        out
    }

    /// `template::split_lanes(profile, gap)`.
    pub fn split_lanes(mouth: &[Lane], gap: f64) -> Vec<Lane> {
        let mut cars: Vec<&Lane> = mouth.iter().collect();
        cars.sort_by(|a, b| a.x.total_cmp(&b.x));
        let ins: Vec<&Lane> = cars.iter().copied().filter(|l| l.way != Way::Out).collect();
        let outs: Vec<&Lane> = cars.iter().copied().filter(|l| l.way == Way::Out).collect();
        if ins.is_empty() || outs.is_empty() || gap <= 0.0 {
            return Vec::new();
        }
        let mean = |v: &[&Lane]| v.iter().map(|l| l.x).sum::<f64>() / v.len() as f64;
        let side_in = if mean(&ins) < mean(&outs) { -1.0 } else { 1.0 };
        let mut out = Vec::new();
        for (lanes, side, way, least) in [(&ins, side_in, Way::In, 3.5), (&outs, -side_in, Way::Out, 4.0)] {
            let mut order: Vec<&Lane> = lanes.to_vec();
            order.sort_by(|a, b| (a.x * side).total_cmp(&(b.x * side)));
            let mut edge = gap / 2.0;
            for l in order {
                let w = l.width.max(least);
                out.push(Lane { x: side * (edge + w / 2.0), width: w, way });
                edge += w;
            }
        }
        out.sort_by(|a, b| a.x.total_cmp(&b.x));
        out
    }
}

// ------------------------------------------------------------------------------------------
// The designer.
// ------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GKind {
    Plain,
    Complex,
    Ring(usize),
    Mini,
    Merge(usize),
}

#[derive(Clone, Debug)]
struct Group {
    nodes: Vec<usize>,
    kind: GKind,
    /// Corners made this much smaller (1: as the classes want).
    scale: f64,
    /// No crosswalks, kits or slip lanes on these arms (street, at_end).
    plain_arms: BTreeSet<(usize, bool)>,
    /// No kits at all.
    no_kits: bool,
    alive: bool,
    /// Arms aimed at the point their street reaches this far out (m) from its node, not along
    /// its first metres (it bends away before the arm ends).
    aim: BTreeMap<(usize, bool), f64>,
    /// Every arm from the centre itself (no arm off to the side through its own node): the
    /// last way to make several nodes one junction the app can build.
    radial: bool,
    /// Arms held to at most this reach (m) for their streets' sake.
    cap: BTreeMap<(usize, bool), f64>,
    /// The outline kept to the kerbs (no footways round the corners): a street runs close by.
    bare: bool,
    /// Arms close together part as a fork (a short gore), not round one plate's corner.
    fork: bool,
}

/// A junction laid out, with what is needed to check it against its neighbours.
#[derive(Clone, Debug)]
struct Built {
    /// The junction object's plan fails (problems, or a roadway crossing itself): the app
    /// could not build it.
    plan_bad: bool,
    j: Junction,
    /// For every arm: where its own node lies along it (m from the centre).
    t0: Vec<f64>,
    bbox: Bbox,
    problems: Vec<String>,
}

struct Designer<'a> {
    net: &'a StreetNet,
    sections: &'a [Section],
    input: &'a Input,
    inc: Vec<Vec<(usize, bool)>>,
    len: Vec<f64>,
    absorbed: BTreeSet<usize>,
    /// Streets kept between two junctions split apart again: never one junction across them.
    apart: BTreeSet<usize>,
    groups: Vec<Group>,
    group_of: Vec<Option<usize>>,
    built: Vec<Option<Built>>,
    notes: Vec<String>,
    /// Crossing places: OSM crossing nodes and the middles of crossing ways.
    crossings: Vec<V2>,
    crossing_grid: geom::Grid,
    /// Traffic signals as points.
    signals: Vec<V2>,
    signal_grid: geom::Grid,
    merge_of: BTreeMap<usize, usize>,
    /// Junctions made one (to undo where the one fails): kept group, the group gone (None
    /// for a joint node taken in), the nodes it brought, the street inside, kinds before.
    merges: Vec<Merged>,
}

struct Merged {
    keep: usize,
    gone: Option<usize>,
    nodes: Vec<usize>,
    street: usize,
    kinds: (GKind, GKind),
}

fn kind_of_street(net: &StreetNet, s: usize) -> Kind {
    net.streets[s].kind
}

/// A plain section for a street that has none (sections shorter than the streets).
fn fallback_section(kind: Kind) -> Section {
    let side = Side { shoulder: 0.0, kerb: 0.15, verge: 0.0, verge_surface: Surface::Grass, sidewalk: if kind.class() <= 1 { 2.0 } else { 0.0 }, sidewalk_surface: Surface::PavingStones };
    Section {
        lanes_fwd: 1,
        lanes_back: 1,
        lane_width: if kind.class() == 0 { 3.5 } else { 3.0 },
        median: Median::None,
        median_width: 0.0,
        sides: [side, side],
        surface: Surface::Asphalt,
        markings: Markings::default(),
        style: "fallback".into(),
    }
}

impl<'a> Designer<'a> {
    fn new(net: &'a StreetNet, sections: &'a [Section], input: &'a Input) -> Self {
        let inc = net.incidence();
        let len = net.streets.iter().map(|s| geom::length(&s.axis)).collect();
        let mut crossings: Vec<V2> = input.points.iter().filter(|p| p.tag("highway") == "crossing").map(|p| p.at).collect();
        for p in net.paths.iter().filter(|p| p.crossing) {
            let l = geom::length(&p.pts);
            if l > 0.0 {
                crossings.push(geom::point_at(&p.pts, l * 0.5).0);
            }
        }
        let mut crossing_grid = geom::Grid::new(40.0);
        for (i, c) in crossings.iter().enumerate() {
            crossing_grid.insert(i, Bbox::of(&[*c]));
        }
        let signals: Vec<V2> = input.points.iter().filter(|p| p.tag("highway") == "traffic_signals").map(|p| p.at).collect();
        let mut signal_grid = geom::Grid::new(40.0);
        for (i, c) in signals.iter().enumerate() {
            signal_grid.insert(i, Bbox::of(&[*c]));
        }
        let mut merge_of = BTreeMap::new();
        for (i, m) in net.merges.iter().enumerate() {
            merge_of.entry(m.node).or_insert(i);
        }
        Designer { net, sections, input, inc, len, absorbed: BTreeSet::new(), apart: BTreeSet::new(), groups: Vec::new(), group_of: vec![None; net.nodes.len()], built: Vec::new(), notes: Vec::new(), crossings, crossing_grid, signals, signal_grid, merge_of, merges: Vec::new() }
    }

    fn degree(&self, node: usize) -> usize {
        self.inc[node].iter().filter(|(s, _)| !self.absorbed.contains(s)).count()
    }

    fn section(&self, s: usize, at_end: bool) -> Section {
        let sec = self.sections.get(s).cloned().unwrap_or_else(|| fallback_section(self.net.streets[s].kind));
        if at_end {
            sec.reversed()
        } else {
            sec
        }
    }

    /// The street as a line leaving node end `at_end`.
    fn out_line(&self, s: usize, at_end: bool) -> Vec<V2> {
        let mut p = self.net.streets[s].axis.clone();
        if at_end {
            p.reverse();
        }
        p
    }

    /// Is the street's other end at a junction (so only its near half is ours to read)?
    fn other_end_node(&self, s: usize, at_end: bool) -> usize {
        let st = &self.net.streets[s];
        if at_end {
            st.from
        } else {
            st.to
        }
    }

    fn run(mut self) -> Layout {
        let n_nodes = self.net.nodes.len();
        // the junction nodes
        let mut ring_node: BTreeMap<usize, usize> = BTreeMap::new();
        for (i, r) in self.net.rings.iter().enumerate() {
            if r.node < n_nodes {
                ring_node.entry(r.node).or_insert(i);
            }
        }
        for node in 0..n_nodes {
            let deg = self.degree(node);
            let kind = if let Some(&r) = ring_node.get(&node) {
                GKind::Ring(r)
            } else if deg >= 3 && self.net.nodes[node].mini_roundabout {
                GKind::Mini
            } else if deg >= 3 && self.merge_of.contains_key(&node) {
                GKind::Merge(self.merge_of[&node])
            } else if deg >= 3 {
                GKind::Plain
            } else {
                continue;
            };
            self.group_of[node] = Some(self.groups.len());
            self.groups.push(Group { nodes: vec![node], kind, scale: 1.0, plain_arms: BTreeSet::new(), no_kits: false, alive: true, aim: BTreeMap::new(), radial: false, cap: BTreeMap::new(), bare: false, fork: false });
        }
        self.built = vec![None; self.groups.len()];
        let mut accepted: BTreeSet<usize> = BTreeSet::new();
        let mut accepted_into: BTreeSet<(usize, usize)> = BTreeSet::new();
        let mut aimed: BTreeMap<(usize, (usize, bool)), u32> = BTreeMap::new();
        let mut accepted_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
        for _round in 0..400 {
            for g in 0..self.groups.len() {
                if self.groups[g].alive && self.built[g].is_none() {
                    self.built[g] = Some(self.build(g));
                }
            }
            let mut changed = false;
            let mut aiming: BTreeSet<usize> = BTreeSet::new();
            // streets too short between their junctions' arms
            let mut worst: Vec<(f64, usize, f64)> = Vec::new();
            for s in 0..self.net.streets.len() {
                if self.absorbed.contains(&s) || self.net.streets[s].ring.is_some() {
                    continue;
                }
                let same = self.group_of[self.net.streets[s].from].is_some() && self.group_of[self.net.streets[s].from] == self.group_of[self.net.streets[s].to];
                if accepted.contains(&s) && !same {
                    continue;
                }
                if let Some((raw, bent)) = self.room(s) {
                    let mut room = raw;
                    // an arm pointing off its street: aimed at where the street is at its end
                    for (g, at_end, k, reach) in bent {
                        let key = (s, at_end);
                        let ring = matches!(self.groups[g].kind, GKind::Ring(_));
                        let t0 = self.built[g].as_ref().map_or(0.0, |b| b.t0[k]);
                        let want = (reach - t0).max(4.0);
                        let tries = aimed.get(&(g, key)).copied().unwrap_or(0);
                        if !ring && !same && tries < 2 {
                            aimed.insert((g, key), tries + 1);
                            let was = self.groups[g].aim.get(&key).copied().unwrap_or(0.0);
                            let aim = want.max(was).min(60.0).min(self.len[s]);
                            self.groups[g].aim.insert(key, aim);
                            self.dirty(g);
                            aiming.insert(g);
                            changed = true;
                        } else {
                            room = room.min(-1.0);
                        }
                    }
                    if room < CLUSTER_GAP - 1e-6 {
                        worst.push((room, s, raw));
                    }
                }
            }
            worst.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let mut touched: BTreeSet<usize> = aiming;
            for &(room, s, raw) in &worst {
                let st = &self.net.streets[s];
                let (ga, gb) = (self.group_of[st.from], self.group_of[st.to]);
                if ga.is_some_and(|g| touched.contains(&g)) || gb.is_some_and(|g| touched.contains(&g)) {
                    continue;
                }
                match (ga, gb) {
                    (Some(a), Some(b)) if a == b => {
                        // (a short loop back into the same junction: inside it)
                        if room < 4.0 || self.len[s] < 30.0 {
                            self.absorbed.insert(s);
                            self.dirty(a);
                            touched.insert(a);
                            changed = true;
                        } else {
                            accepted.insert(s);
                        }
                    }
                    (Some(a), Some(b)) => {
                        // first the extras on the two arms, then one junction, else smaller
                        if self.drop_extras(a, s, false) | self.drop_extras(b, s, true) {
                            touched.extend([a, b]);
                            changed = true;
                            continue;
                        }
                        if raw < CLUSTER_GAP && self.tighten(s, raw) {
                            touched.extend([a, b]);
                            changed = true;
                            continue;
                        }
                        let clusterable = |k: GKind| matches!(k, GKind::Plain | GKind::Complex);
                        let mut nodes: Vec<usize> = self.groups[a].nodes.iter().chain(&self.groups[b].nodes).copied().collect();
                        nodes.sort_unstable();
                        let wide = nodes.iter().flat_map(|p| nodes.iter().map(move |q| (*p, *q))).map(|(p, q)| (self.net.nodes[p].at - self.net.nodes[q].at).length()).fold(0.0, f64::max);
                        // (a junction hard by a roundabout's edge becomes part of it)
                        let ring_side = [(a, b), (b, a)].into_iter().find(|&(r, o)| {
                            matches!(self.groups[r].kind, GKind::Ring(_))
                                && matches!(self.groups[o].kind, GKind::Plain | GKind::Complex | GKind::Mini)
                                && self.built[r].as_ref().and_then(|br| br.j.ring.as_ref().map(|rl| (br.j.centre, rl.radius))).is_some_and(|(c, r)| self.groups[o].nodes.iter().all(|nd| (self.net.nodes[*nd].at - c).length() <= r + 30.0))
                        });
                        let merge_side = [(a, b), (b, a)].into_iter().find(|&(m, o)| matches!(self.groups[m].kind, GKind::Merge(_)) && clusterable(self.groups[o].kind));
                        // (a junction of the two would not plan with arms side by side: they
                        // stay apart while the street between has room, or fork)
                        let fans = clusterable(self.groups[a].kind) && clusterable(self.groups[b].kind) && wide <= MAX_CLUSTER && room >= 0.0 && { let side = self.side_by_side(a, b); !side.is_empty() && self.one_fails(a, b, s, &side) };
                        if raw < CLUSTER_GAP && self.shrink(a) | self.shrink(b) {
                            // (two junctions, smaller, before one big one)
                            touched.extend([a, b]);
                            changed = true;
                        } else if clusterable(self.groups[a].kind) && clusterable(self.groups[b].kind) && wide <= MAX_CLUSTER && !fans && !self.apart.contains(&s) {
                            self.union(a, b, s);
                            touched.extend([a, b]);
                            changed = true;
                        } else if let Some((r, o)) = ring_side {
                            let kind = self.groups[r].kind;
                            self.union(r, o, s);
                            let keep = r.min(o);
                            self.groups[keep].kind = kind;
                            touched.extend([a, b]);
                            changed = true;
                        } else if let (Some((m, _)), true) = (merge_side, wide <= MAX_CLUSTER && room < 0.0) {
                            // (a slip road joining hard by a junction: one junction, the merge's
                            // priority given up)
                            self.groups[m].kind = GKind::Plain;
                            self.union(a, b, s);
                            touched.extend([a, b]);
                            changed = true;
                        } else if (room < 0.0 || fans) && (self.fork(a, Some((s, false))) | self.fork(b, Some((s, true)))) {
                            // (two arms side by side reaching far out for their corner: a fork)
                            touched.extend([a, b]);
                            changed = true;
                        } else if room < 0.0 && (self.split(a) || self.split(b)) {
                            // (one junction of several whose arm leaves the street no room: apart
                            // again, the street between kept)
                            touched.extend([a, b]);
                            changed = true;
                        } else {
                            accepted.insert(s);
                            let at = self.net.nodes[st.from].at.lerp(self.net.nodes[st.to].at, 0.5);
                            self.notes.push(format!("junction: street {s} at ({:.0}, {:.0}) is {:.1} m between its junctions' arms (wanted {CLUSTER_GAP} m)", at.x, at.y, room + 0.0));
                        }
                    }
                    (Some(a), None) | (None, Some(a)) => {
                        let other = if ga.is_some() { st.to } else { st.from };
                        let free = self.degree(other) == 1;
                        let joint = self.degree(other) == 2;
                        if self.drop_extras(a, s, ga.is_none()) {
                            touched.insert(a);
                            changed = true;
                        } else if raw < CLUSTER_GAP && self.tighten(s, raw) {
                            touched.insert(a);
                            changed = true;
                        } else if free && raw < CLUSTER_GAP {
                            // a dead end or a stub off the map that the junction swallows: left out
                            self.absorbed.insert(s);
                            self.notes.push(format!("junction: stub street {s} ({:.1} m) lies inside its junction: left out", self.len[s]));
                            self.dirty(a);
                            self.settle(a);
                            touched.insert(a);
                            changed = true;
                        } else if let Some(back) = joint.then(|| self.loop_back(a, other, s)).flatten() {
                            // (a short loop out of the junction and back through a node of two:
                            // inside it)
                            self.absorbed.insert(s);
                            self.absorbed.insert(back);
                            self.notes.push(format!("junction: loop of streets {s} and {back} lies inside its junction: left out"));
                            self.dirty(a);
                            self.settle(a);
                            touched.insert(a);
                            changed = true;
                        } else if raw < CLUSTER_GAP && self.shrink(a) {
                            touched.insert(a);
                            changed = true;
                        } else if joint && !self.apart.contains(&s) && self.take_joint(a, other, s) {
                            // (the street on through the joint node becomes the arm)
                            touched.insert(a);
                            changed = true;
                        } else if room < 0.0 && self.fork(a, Some((s, ga.is_none()))) {
                            touched.insert(a);
                            changed = true;
                        } else if room < 0.0 && self.split(a) {
                            touched.insert(a);
                            changed = true;
                        } else {
                            accepted.insert(s);
                            let at = self.net.nodes[other].at;
                            self.notes.push(format!("junction: street {s} by ({:.0}, {:.0}) is {:.1} m between its junction's arm and its other end", at.x, at.y, room));
                        }
                    }
                    (None, None) => {}
                }
            }
            if changed {
                continue;
            }
            // streets running into a junction they are no arm of: its extras off, its corners
            // and arms held smaller, or one junction with the one the street is an arm of
            for (s, g) in self.intrusions() {
                if touched.contains(&g) || accepted_into.contains(&(s, self.groups[g].nodes[0])) {
                    continue;
                }
                let st = &self.net.streets[s];
                let other = [st.from, st.to].into_iter().filter_map(|n| self.group_of[n]).find(|h| *h != g);
                let joinable = |k: GKind| matches!(k, GKind::Plain | GKind::Complex) || matches!(k, GKind::Merge(_));
                if self.drop_all_extras(g) || self.hold_arms_near(g, s) || self.shrink(g) || !std::mem::replace(&mut self.groups[g].bare, true) {
                    self.dirty(g);
                    touched.insert(g);
                    changed = true;
                } else if let Some(h) = other.filter(|h| !touched.contains(h) && joinable(self.groups[*h].kind) && joinable(self.groups[g].kind)) {
                    let wide = self.groups[g].nodes.iter().chain(&self.groups[h].nodes).flat_map(|p| self.groups[g].nodes.iter().chain(&self.groups[h].nodes).map(move |q| (*p, *q))).map(|(p, q)| (self.net.nodes[p].at - self.net.nodes[q].at).length()).fold(0.0, f64::max);
                    if wide <= MAX_CLUSTER {
                        // (the street is an arm of the one junction: it runs out of it, not
                        // inside it; a merge gives up its priority)
                        for x in [g, h] {
                            if matches!(self.groups[x].kind, GKind::Merge(_)) {
                                self.groups[x].kind = GKind::Plain;
                            }
                        }
                        self.union(g, h, NO_STREET);
                        touched.extend([g, h]);
                        changed = true;
                    } else if self.fork(g, None) {
                        touched.insert(g);
                        changed = true;
                    } else {
                        accepted_into.insert((s, self.groups[g].nodes[0]));
                    }
                } else if self.fork(g, None) {
                    touched.insert(g);
                    changed = true;
                } else {
                    accepted_into.insert((s, self.groups[g].nodes[0]));
                    let c = self.built[g].as_ref().map_or(V2::ZERO, |b| b.j.centre);
                    self.notes.push(format!("junction: street {s} runs into the junction at ({:.0}, {:.0})", c.x, c.y));
                }
            }
            if changed {
                continue;
            }
            // a merged junction whose plan fails is no junction: split it again, the street
            // between left as it is
            for g in 0..self.groups.len() {
                if self.groups[g].alive && self.built[g].as_ref().is_some_and(|b| b.plan_bad) {
                    if self.groups[g].nodes.len() > 1 && !self.groups[g].radial && !matches!(self.groups[g].kind, GKind::Ring(_)) {
                        self.groups[g].radial = true;
                        self.dirty(g);
                        changed = true;
                        continue;
                    }
                    let street = self.merges.iter().rev().find(|m| m.keep == g).map(|m| m.street);
                    if self.unmerge(g) {
                        if let Some(st) = street {
                            accepted.insert(st);
                            self.notes.push(format!("junction: street {st} kept between two junctions: as one their plan fails"));
                        }
                        changed = true;
                    }
                }
            }
            if changed {
                continue;
            }
            // junction outlines overlapping
            let alive: Vec<usize> = (0..self.groups.len()).filter(|g| self.groups[*g].alive).collect();
            let mut grid = geom::Grid::new(50.0);
            for &g in &alive {
                grid.insert(g, self.built[g].as_ref().unwrap().bbox);
            }
            let mut pairs: Vec<(usize, usize)> = Vec::new();
            for &g in &alive {
                let bg = self.built[g].as_ref().unwrap();
                for h in grid.query(bg.bbox) {
                    if h <= g || accepted_pairs.contains(&(g, h)) {
                        continue;
                    }
                    let bh = self.built[h].as_ref().unwrap();
                    if bg.bbox.overlaps(&bh.bbox) && rings_overlap(&bg.j.outline, &bh.j.outline) {
                        pairs.push((g, h));
                    }
                }
            }
            for (g, h) in pairs {
                if touched.contains(&g) || touched.contains(&h) {
                    continue;
                }
                // joined by a street: one junction; else both smaller
                let link = self.groups[g].nodes.iter().flat_map(|n| self.inc[*n].iter()).find(|(s, _)| {
                    let st = &self.net.streets[*s];
                    !self.absorbed.contains(s) && (self.group_of[st.from] == Some(h) || self.group_of[st.to] == Some(h))
                }).copied();
                let clusterable = |k: GKind| matches!(k, GKind::Plain | GKind::Complex);
                let mut nodes: Vec<usize> = self.groups[g].nodes.iter().chain(&self.groups[h].nodes).copied().collect();
                nodes.sort_unstable();
                let wide = nodes.iter().flat_map(|p| nodes.iter().map(move |q| (*p, *q))).map(|(p, q)| (self.net.nodes[p].at - self.net.nodes[q].at).length()).fold(0.0, f64::max);
                let link = link.filter(|(s, _)| !accepted.contains(s));
                let merge_side = [g, h].into_iter().find(|m| matches!(self.groups[*m].kind, GKind::Merge(_)));
                let other_ok = merge_side.is_some_and(|m| {
                    let o = if m == g { h } else { g };
                    matches!(self.groups[o].kind, GKind::Plain | GKind::Complex | GKind::Merge(_))
                });
                if self.drop_all_extras(g) | self.drop_all_extras(h) || self.hold_arms_into(g, h) | self.hold_arms_into(h, g) || self.shrink(g) | self.shrink(h) {
                    // (apart and smaller first)
                    touched.extend([g, h]);
                    changed = true;
                } else if let (Some((s, _)), true) = (link, clusterable(self.groups[g].kind) && clusterable(self.groups[h].kind) && wide <= MAX_CLUSTER) {
                    self.union(g, h, s);
                    touched.extend([g, h]);
                    changed = true;
                } else if let (None, true, true) = (link, wide <= MAX_CLUSTER * 0.5, matches!(self.groups[g].kind, GKind::Plain | GKind::Complex | GKind::Merge(_)) && matches!(self.groups[h].kind, GKind::Plain | GKind::Complex | GKind::Merge(_))) {
                    // (no street between, the two lying on each other: one junction)
                    for x in [g, h] {
                        if matches!(self.groups[x].kind, GKind::Merge(_)) {
                            self.groups[x].kind = GKind::Plain;
                        }
                    }
                    self.union(g, h, NO_STREET);
                    touched.extend([g, h]);
                    changed = true;
                } else if let (Some((s, _)), Some(_), true) = (link, merge_side, wide <= MAX_CLUSTER) {
                    if other_ok {
                        // (a merge hard by another junction: one junction, the merge's priority
                        // given up)
                        for x in [g, h] {
                            if matches!(self.groups[x].kind, GKind::Merge(_)) {
                                self.groups[x].kind = GKind::Plain;
                            }
                        }
                        self.union(g, h, s);
                        touched.extend([g, h]);
                        changed = true;
                    } else if self.fork(g, None) | self.fork(h, None) {
                        touched.extend([g, h]);
                        changed = true;
                    } else {
                        accepted_pairs.insert((g, h));
                    }
                } else if self.fork(g, None) | self.fork(h, None) {
                    touched.extend([g, h]);
                    changed = true;
                } else {
                    accepted_pairs.insert((g, h));
                    let (c, d) = (self.built[g].as_ref().unwrap().j.centre, self.built[h].as_ref().unwrap().j.centre);
                    self.notes.push(format!("junction: the junctions at ({:.0}, {:.0}) and ({:.0}, {:.0}) overlap", c.x, c.y, d.x, d.y));
                }
            }
            if !changed {
                break;
            }
        }
        self.finish()
    }

    /// The room (m) a street has between its two end frames, measured along the street
    /// (negative: out of order), with an arm pointing more than `MAX_ARM_TURN` off the
    /// street's own way counted as no room; None when neither end is at a junction.
    fn room(&self, s: usize) -> Option<(f64, Vec<(usize, bool, usize, f64)>)> {
        let st = &self.net.streets[s];
        let axis = &st.axis;
        let len = self.len[s];
        if axis.len() < 2 {
            return None;
        }
        let mut along = [0.0, len];
        let mut any = false;
        let mut bent = Vec::new();
        for (node, at_end) in [(st.from, false), (st.to, true)] {
            let Some(g) = self.group_of[node] else { continue };
            let b = self.built[g].as_ref()?;
            let k = b.j.arms.iter().position(|a| a.street == s && a.at_end == at_end)?;
            let arm = &b.j.arms[k];
            let p = b.j.centre + arm.at(arm.reach, 0.0);
            let t = along_line(axis, len, p);
            along[at_end as usize] = t;
            any = true;
            // (the arm points out of the junction: along the street at its start, against it
            // at its end)
            let way = way_at(axis, len, t);
            let want = if at_end { geom::norm_deg(arm.heading + 180.0) } else { arm.heading };
            let off = geom::project(axis, p).1.abs();
            let slack = if b.j.ring.is_some() { 0.0 } else { 3.0 };
            if geom::turn(way, want).abs() > MAX_ARM_TURN - slack || off > arm.section.roadway_width() * 0.5 + MAX_ARM_OFF - 1.0 {
                bent.push((g, at_end, k, arm.reach));
            }
        }
        if !any {
            return None;
        }
        Some((along[1] - along[0], bent))
    }

    /// A street through a node of two (`joint`) taken into junction `g`: the joint node joins
    /// the group, the street between is inside it.
    fn take_joint(&mut self, g: usize, joint: usize, s: usize) -> bool {
        if self.group_of[joint].is_some() || self.net.nodes[joint].map_edge {
            return false;
        }
        let at = self.net.nodes[joint].at;
        let wide = self.groups[g].nodes.iter().map(|n| (self.net.nodes[*n].at - at).length()).fold(0.0, f64::max);
        let ring = matches!(self.groups[g].kind, GKind::Ring(_));
        if wide > if ring { MAX_CLUSTER * 1.5 } else { MAX_CLUSTER } {
            return false;
        }
        self.merges.push(Merged { keep: g, gone: None, nodes: vec![joint], street: s, kinds: (self.groups[g].kind, GKind::Plain) });
        self.groups[g].nodes.push(joint);
        self.groups[g].nodes.sort_unstable();
        self.group_of[joint] = Some(g);
        if !ring {
            self.groups[g].kind = GKind::Complex;
        }
        self.absorbed.insert(s);
        self.dirty(g);
        true
    }

    /// The level a street is on (bridges one up, tunnels one down).
    fn level(&self, s: usize) -> i8 {
        let st = &self.net.streets[s];
        st.layer + st.bridge as i8 - st.tunnel as i8
    }

    /// Streets whose roadway (kerb to kerb) runs into the outline of a junction they are no
    /// arm of, on its level: (street, group).
    fn intrusions(&self) -> Vec<(usize, usize)> {
        let mut grid = geom::Grid::new(50.0);
        let alive: Vec<usize> = (0..self.groups.len()).filter(|g| self.groups[*g].alive && self.built[*g].is_some()).collect();
        for &g in &alive {
            grid.insert(g, self.built[g].as_ref().unwrap().bbox);
        }
        let mut out = Vec::new();
        for (s, st) in self.net.streets.iter().enumerate() {
            if self.absorbed.contains(&s) || st.ring.is_some() || st.axis.len() < 2 {
                continue;
            }
            let half = self.sections.get(s).map_or(3.0, |x| x.roadway_width() * 0.5);
            let bb = Bbox::of(&st.axis).grow(half);
            let lv = self.level(s);
            let len = self.len[s];
            for g in grid.query(bb) {
                let b = self.built[g].as_ref().unwrap();
                if b.j.arms.iter().any(|a| a.street == s) || !b.bbox.overlaps(&bb) || !b.j.arms.iter().any(|a| self.level(a.street) == lv) {
                    continue;
                }
                let r = &b.j.outline;
                if r.len() < 3 {
                    continue;
                }
                let mut t = 0.0;
                let mut hit = false;
                while t <= len && !hit {
                    let (p, d) = geom::point_at(&st.axis, t);
                    let n = V2::new(d.y, -d.x);
                    hit = [-half - 1.0, -half * 0.5, 0.0, half * 0.5, half + 1.0].iter().any(|x| geom::inside(r, p + n * *x));
                    t += 2.0;
                }
                if hit {
                    out.push((s, g));
                }
            }
        }
        out
    }

    /// The arms of `g` whose bands street `s` comes near held to what their plan needs; false
    /// when none can be.
    fn hold_arms_near(&mut self, g: usize, s: usize) -> bool {
        let Some(b) = self.built[g].as_ref() else { return false };
        let st = &self.net.streets[s];
        let half = self.sections.get(s).map_or(3.0, |x| x.roadway_width() * 0.5);
        let mut any = false;
        let mut caps = Vec::new();
        for a in &b.j.arms {
            let spare = a.reach - (a.need + REACH_MARGIN);
            let held = self.groups[g].cap.get(&(a.street, a.at_end)).copied();
            if spare < 0.25 || held.is_some_and(|c| a.reach > c + 0.25) {
                continue;
            }
            // (the street within the arm's band out to its reach)
            let near = st.axis.iter().any(|q| {
                let v = *q - b.j.centre;
                let t = v.dot(geom::dir(a.heading));
                let x = v.dot(geom::right(a.heading)) - a.shift;
                t > 0.0 && t < a.reach + half && x > -a.section.kerb_offset(0) - a.section.sides[0].outside() - half - 2.0 && x < a.section.kerb_offset(1) + a.section.sides[1].outside() + half + 2.0
            });
            if near {
                caps.push(((a.street, a.at_end), a.need + REACH_MARGIN));
                any = true;
            }
        }
        for (k, c) in caps {
            self.groups[g].cap.insert(k, c);
        }
        if any {
            self.dirty(g);
        }
        any
    }

    /// The arms of `g` whose bands run into junction `h`'s outline held to what their plan
    /// needs; false when none can be.
    fn hold_arms_into(&mut self, g: usize, h: usize) -> bool {
        let (Some(b), Some(o)) = (self.built[g].as_ref(), self.built[h].as_ref()) else { return false };
        let mut caps = Vec::new();
        for a in &b.j.arms {
            let spare = a.reach - (a.need + REACH_MARGIN);
            let held = self.groups[g].cap.get(&(a.street, a.at_end)).copied();
            if spare < 0.25 || held.is_some_and(|c| a.reach > c + 0.25) {
                continue;
            }
            let (l, r) = (-a.section.kerb_offset(0) - a.section.sides[0].outside(), a.section.kerb_offset(1) + a.section.sides[1].outside());
            let t0 = (a.need + REACH_MARGIN).min(a.reach);
            let band: Vec<V2> = [a.at(t0, l), a.at(a.reach, l), a.at(a.reach, r), a.at(t0, r)].iter().map(|p| *p + b.j.centre).collect();
            if rings_overlap(&band, &o.j.outline) {
                caps.push(((a.street, a.at_end), a.need + REACH_MARGIN));
            }
        }
        let any = !caps.is_empty();
        for (k, c) in caps {
            self.groups[g].cap.insert(k, c);
        }
        if any {
            self.dirty(g);
        }
        any
    }

    /// Arms on street `s` reaching past what their plan needs (to clear their neighbours'
    /// bands) held back so the street keeps `CLUSTER_GAP` between its ends; false when
    /// there is nothing to take back.
    fn tighten(&mut self, s: usize, room: f64) -> bool {
        let st = &self.net.streets[s];
        let mut slack: Vec<(usize, bool, f64, f64)> = Vec::new();
        for (node, at_end) in [(st.from, false), (st.to, true)] {
            let Some(g) = self.group_of[node] else { continue };
            let Some(b) = self.built[g].as_ref() else { continue };
            let Some(a) = b.j.arms.iter().find(|a| a.street == s && a.at_end == at_end) else { continue };
            let spare = a.reach - (a.need + REACH_MARGIN);
            // (a hold the junction could not keep, or one already as short as it goes)
            let held = self.groups[g].cap.get(&(s, at_end)).copied();
            if held.is_some_and(|c| a.reach > c + 0.25) {
                continue;
            }
            if spare > 0.25 {
                slack.push((g, at_end, a.reach, spare));
            }
        }
        let total: f64 = slack.iter().map(|x| x.3).sum();
        if total <= 0.25 {
            return false;
        }
        let want = (CLUSTER_GAP - room).max(0.5);
        for (g, at_end, reach, spare) in slack {
            let take = (want * spare / total).min(spare);
            self.groups[g].cap.insert((s, at_end), reach - take);
            self.dirty(g);
        }
        true
    }

    /// The other street through node `joint` when it runs back into group `g` and the loop is
    /// short (under 80 m).
    fn loop_back(&self, g: usize, joint: usize, s: usize) -> Option<usize> {
        let (o, e) = self.inc[joint].iter().copied().find(|(o, _)| *o != s && !self.absorbed.contains(o))?;
        let far = if e { self.net.streets[o].from } else { self.net.streets[o].to };
        (self.group_of[far] == Some(g) && self.len[s] + self.len[o] < 80.0).then_some(o)
    }

    /// A junction left by a dropped street: of one node and two streets alike, they just join
    /// there; with one street or none, it is gone.
    fn settle(&mut self, g: usize) {
        if matches!(self.groups[g].kind, GKind::Ring(_)) {
            return;
        }
        let here: Vec<(usize, bool)> = self.groups[g].nodes.iter().flat_map(|n| self.inc[*n].iter().copied()).filter(|(s, _)| !self.absorbed.contains(s) && self.net.streets[*s].ring.is_none()).collect();
        let alike = |d: &Self| {
            let (a, b) = (d.section(here[0].0, here[0].1), d.section(here[1].0, here[1].1));
            a.lanes_fwd + a.lanes_back == b.lanes_fwd + b.lanes_back && (a.roadway_width() - b.roadway_width()).abs() < 0.5
        };
        let gone = here.len() < 2 || (here.len() == 2 && self.groups[g].nodes.len() == 1 && alike(self));
        if gone {
            for nd in std::mem::take(&mut self.groups[g].nodes) {
                self.group_of[nd] = None;
            }
            self.groups[g].alive = false;
            self.built[g] = None;
        }
    }

    /// Undoes the last merge into `g` (its plan failed); false when there is none.
    fn unmerge(&mut self, g: usize) -> bool {
        let Some(i) = self.merges.iter().rposition(|m| m.keep == g) else { return false };
        let m = self.merges.remove(i);
        self.groups[g].radial = false;
        self.groups[g].nodes.retain(|n| !m.nodes.contains(n));
        self.groups[g].kind = m.kinds.0;
        if self.groups[g].nodes.len() > 1 && matches!(m.kinds.0, GKind::Plain) {
            self.groups[g].kind = GKind::Complex;
        }
        match m.gone {
            Some(h) => {
                self.groups[h].nodes = m.nodes.clone();
                self.groups[h].kind = m.kinds.1;
                self.groups[h].alive = true;
                for &n in &m.nodes {
                    self.group_of[n] = Some(h);
                }
                self.built[h] = None;
            }
            None => {
                for &n in &m.nodes {
                    self.group_of[n] = None;
                }
            }
        }
        self.absorbed.remove(&m.street);
        self.dirty(g);
        true
    }

    fn dirty(&mut self, g: usize) {
        self.built[g] = None;
    }

    /// Takes the crosswalk, kit and slip lane off a street's arm at group `g`; false when it
    /// had none.
    fn drop_extras(&mut self, g: usize, s: usize, at_end: bool) -> bool {
        let Some(b) = self.built[g].as_ref() else { return false };
        let Some(a) = b.j.arms.iter().find(|a| a.street == s && a.at_end == at_end) else { return false };
        let has = a.kit != ArmKit::Plain && a.kit != ArmKit::Splitter || a.slip.is_some() || (a.crosswalk && !matches!(self.groups[g].kind, GKind::Ring(_)));
        // (a neighbour's slip lane round the corner before this arm)
        let n = b.j.arms.len();
        let k = b.j.arms.iter().position(|x| x.street == s && x.at_end == at_end).unwrap();
        let prev = &b.j.arms[(k + n - 1) % n];
        let prev_slip = prev.slip.is_some();
        if !has && !prev_slip {
            return false;
        }
        if self.groups[g].plain_arms.contains(&(s, at_end)) && !prev_slip {
            return false;
        }
        let pk = (prev.street, prev.at_end);
        self.groups[g].plain_arms.insert((s, at_end));
        if prev_slip {
            self.groups[g].plain_arms.insert(pk);
        }
        self.dirty(g);
        true
    }

    fn drop_all_extras(&mut self, g: usize) -> bool {
        let Some(b) = self.built[g].as_ref() else { return false };
        let any = b.j.arms.iter().any(|a| (a.kit != ArmKit::Plain && a.kit != ArmKit::Splitter) || a.slip.is_some());
        if !any || self.groups[g].no_kits {
            return false;
        }
        self.groups[g].no_kits = true;
        self.dirty(g);
        true
    }

    /// Would junctions `a` and `b` as one have arms leaving side by side, one from each
    /// (streets running out parallel, as off a short street between)? Those streets. The app
    /// wants its arms 20° apart: one junction fans them out, and may not plan at all.
    fn side_by_side(&self, a: usize, b: usize) -> Vec<usize> {
        let nodes: Vec<usize> = self.groups[a].nodes.iter().chain(&self.groups[b].nodes).copied().collect();
        let mut out: Vec<(usize, f64, usize)> = Vec::new();
        for &nd in &nodes {
            for &(s, at_end) in &self.inc[nd] {
                // (one-way carriageways of a divided road leave side by side as one junction's
                // arms do)
                if self.absorbed.contains(&s) || self.net.streets[s].ring.is_some() || self.net.streets[s].oneway || nodes.contains(&self.other_end_node(s, at_end)) {
                    continue;
                }
                out.push((nd, robust_heading(&self.out_line(s, at_end), false), s));
            }
        }
        let side = |nd: usize| self.groups[a].nodes.contains(&nd);
        let mut streets: Vec<usize> = Vec::new();
        for (i, p) in out.iter().enumerate() {
            for q in &out[i + 1..] {
                if side(q.0) != side(p.0) && geom::turn(p.1, q.1).abs() < SIDE_BY_SIDE {
                    streets.extend([p.2, q.2]);
                }
            }
        }
        streets
    }

    /// The last merge into `g` undone, its street between kept as it is; false when there is
    /// none (or the street between is already kept).
    fn split(&mut self, g: usize) -> bool {
        // (only a junction of two arms: two streets meeting across several nodes, no real
        // junction; the parts are their own junctions or joints again)
        if self.built[g].as_ref().map_or(true, |b| b.j.arms.len() > 2) {
            return false;
        }
        let Some(m) = self.merges.iter().rev().find(|m| m.keep == g) else { return false };
        let st = m.street;
        if st != NO_STREET && self.apart.contains(&st) {
            return false;
        }
        let gone = m.gone;
        if !self.unmerge(g) {
            return false;
        }
        // (either part left with fewer than two arms is no junction; one of two stays: its
        // streets meet there at an angle the junction rounds)
        for x in std::iter::once(g).chain(gone) {
            let arms = self.groups[x].nodes.iter().flat_map(|n| self.inc[*n].iter()).filter(|(s, _)| !self.absorbed.contains(s) && self.net.streets[*s].ring.is_none()).count();
            if arms < 2 {
                self.settle(x);
            }
        }
        if st != NO_STREET {
            self.apart.insert(st);
            self.notes.push(format!("junction: street {st} kept between two junctions: as one an arm of theirs leaves a street no room"));
        }
        true
    }

    /// Would one junction of `a` and `b` (joined across street `s`) fail to plan and leave
    /// one of `streets` (its arms side by side, fanned out) no room it has now? Tried and
    /// undone.
    fn one_fails(&mut self, a: usize, b: usize, s: usize, streets: &[usize]) -> bool {
        let (ga, gb) = (self.groups[a].clone(), self.groups[b].clone());
        let (ba, bb) = (self.built[a].clone(), self.built[b].clone());
        let (of, absorbed, merges) = (self.group_of.clone(), self.absorbed.clone(), self.merges.len());
        let before: Vec<Option<f64>> = streets.iter().map(|t| self.room(*t).map(|r| r.0)).collect();
        self.union(a, b, s);
        let one = self.build(a.min(b));
        let mut bad = one.plan_bad;
        if bad {
            // (fanned out a little the junction plans: it fails when one of them gives up more
            // room than it keeps, the streets beyond to be squeezed in turn)
            let keep = a.min(b);
            self.built[keep] = Some(one);
            bad = streets.iter().zip(&before).any(|(t, r)| r.is_some_and(|r| self.room(*t).is_some_and(|q| q.0 < r - q.0)));
        }
        (self.groups[a], self.groups[b]) = (ga, gb);
        (self.built[a], self.built[b]) = (ba, bb);
        (self.group_of, self.absorbed) = (of, absorbed);
        self.merges.truncate(merges);
        bad
    }

    /// Arms close together laid as a fork (when `street`'s arm is one of them, or any).
    fn fork(&mut self, g: usize, street: Option<(usize, bool)>) -> bool {
        if self.groups[g].fork || self.groups[g].radial || matches!(self.groups[g].kind, GKind::Ring(_) | GKind::Mini) {
            return false;
        }
        let Some(b) = self.built[g].as_ref() else { return false };
        let arms = &b.j.arms;
        let n = arms.len();
        if n < 3 {
            return false;
        }
        let close = (0..n).any(|k| {
            let j = (k + 1) % n;
            geom::norm_deg(arms[j].heading - arms[k].heading) < FORK_GAP && street.map_or(true, |(s, e)| [k, j].iter().any(|&m| arms[m].street == s && arms[m].at_end == e))
        });
        if !close {
            return false;
        }
        self.groups[g].fork = true;
        self.dirty(g);
        true
    }

    /// Smaller corners at group `g`; false when they are as small as they go.
    fn shrink(&mut self, g: usize) -> bool {
        if self.groups[g].scale <= MIN_SCALE + 1e-9 {
            return false;
        }
        self.groups[g].scale = (self.groups[g].scale * 0.6).max(MIN_SCALE);
        self.groups[g].no_kits = true;
        self.dirty(g);
        true
    }

    fn union(&mut self, a: usize, b: usize, s: usize) {
        let (keep, gone) = (a.min(b), a.max(b));
        let nodes = std::mem::take(&mut self.groups[gone].nodes);
        self.merges.push(Merged { keep, gone: Some(gone), nodes: nodes.clone(), street: s, kinds: (self.groups[keep].kind, self.groups[gone].kind) });
        for &n in &nodes {
            self.group_of[n] = Some(keep);
        }
        self.groups[keep].nodes.extend(nodes);
        self.groups[keep].nodes.sort_unstable();
        self.groups[keep].kind = GKind::Complex;
        // (shrunk only to keep them apart: one junction has its corners again)
        self.groups[keep].scale = 1.0;
        let pa = std::mem::take(&mut self.groups[gone].plain_arms);
        self.groups[keep].plain_arms.extend(pa);
        let aim = std::mem::take(&mut self.groups[gone].aim);
        self.groups[keep].aim.extend(aim);
        let cap = std::mem::take(&mut self.groups[gone].cap);
        self.groups[keep].cap.extend(cap);
        self.groups[gone].alive = false;
        self.built[gone] = None;
        if s != NO_STREET {
            self.absorbed.insert(s);
        }
        self.dirty(keep);
    }

    // --------------------------------------------------------------------------------------
    // One junction.
    // --------------------------------------------------------------------------------------

    fn build(&self, g: usize) -> Built {
        // (a fork whose plan fails is laid as a plain plate after all)
        let (b, forked) = self.build_as(g, self.groups[g].fork);
        if b.plan_bad && forked {
            return self.build_as(g, false).0;
        }
        b
    }

    /// The junction of group `g`; `fork`: arms close together part as a Y (returned: whether
    /// any did).
    fn build_as(&self, g: usize, fork: bool) -> (Built, bool) {
        let grp = &self.groups[g];
        let net = self.net;
        let seed = self.input.seed;
        let first = grp.nodes[0];
        let pick = |salt: i64| geom::hash01(first as i64, salt, seed);
        let ring = match grp.kind {
            GKind::Ring(r) => net.rings.get(r),
            _ => None,
        };
        let centre = match ring {
            Some(r) => r.centre,
            None => grp.nodes.iter().map(|n| net.nodes[*n].at).sum::<V2>() / grp.nodes.len() as f64,
        };
        let single = grp.nodes.len() == 1;
        // the arms: every street leaving a node of the group (not those inside it)
        struct Seed {
            street: usize,
            at_end: bool,
            node: usize,
            heading: f64,
            section: Section,
            kind: Kind,
            link: bool,
        }
        let mut seeds: Vec<Seed> = Vec::new();
        for &node in &grp.nodes {
            for &(s, at_end) in &self.inc[node] {
                if self.absorbed.contains(&s) {
                    continue;
                }
                let line = self.out_line(s, at_end);
                let other = self.other_end_node(s, at_end);
                let far_junction = self.group_of.get(other).copied().flatten().is_some() && other != node;
                let heading = match (ring, grp.aim.get(&(s, at_end))) {
                    (Some(r), _) => radial_heading(&line, r.centre, r.radius),
                    (None, Some(&aim)) => {
                        // (between the line to that point and the street's own way there: the
                        // arm ends near the street, not far across its bend)
                        let len = geom::length(&line);
                        let p = geom::point_at(&line, aim.min(len)).0;
                        if (p - line[0]).length() > 1.0 {
                            let chord = geom::heading_of(p - line[0]);
                            let way = way_at(&line, len, aim);
                            geom::norm_deg(chord + geom::turn(chord, way) * 0.5)
                        } else {
                            robust_heading(&line, far_junction)
                        }
                    }
                    (None, None) => robust_heading(&line, far_junction),
                };
                seeds.push(Seed { street: s, at_end, node, heading, section: self.section(s, at_end), kind: kind_of_street(net, s), link: net.streets[s].link });
            }
        }
        let n = seeds.len();
        let mut problems = Vec::new();
        // the headings set clean: a road through straight, side roads square to it
        let mut headings: Vec<f64> = seeds.iter().map(|s| s.heading).collect();
        let ranks: Vec<u8> = seeds.iter().map(|s| s.kind.rank()).collect();
        let widths: Vec<f64> = seeds.iter().map(|s| s.section.roadway_width()).collect();
        let merge: Option<&Merge> = match grp.kind {
            GKind::Merge(m) => net.merges.get(m),
            _ => None,
        };
        let mut fixed = vec![false; n];
        let through = through_pair(&headings, &ranks, &widths, merge.map(|m| (m.main_in, m.main_out)), &seeds.iter().map(|s| s.street).collect::<Vec<_>>());
        if ring.is_none() {
            if let Some((i, k)) = through {
                let off = 180.0 - geom::turn(headings[i], headings[k]).abs();
                if off <= 12.0 && (single || seeds[i].node == seeds[k].node) {
                    let a = geom::norm_deg(headings[i] + geom::turn(headings[i], headings[k] + 180.0) / 2.0);
                    headings[i] = a;
                    headings[k] = geom::norm_deg(a + 180.0);
                    fixed[i] = true;
                    fixed[k] = true;
                    if single && merge.is_none() {
                        // (side roads within a few degrees of square set square)
                        for m in 0..n {
                            if fixed[m] {
                                continue;
                            }
                            let rel = geom::turn(a, headings[m]);
                            let sq = (rel / 90.0).round() * 90.0;
                            if (rel - sq).abs() <= 8.0 {
                                let h = geom::norm_deg(a + sq);
                                let clear = (0..n).filter(|o| *o != m).all(|o| geom::turn(headings[o], h).abs() >= 35.0f64.min(geom::turn(headings[o], headings[m]).abs()));
                                if clear {
                                    headings[m] = h;
                                }
                            }
                        }
                    }
                }
            }
            // (a through road keeps its line and the rest turn up to 25°; failing that,
            // everything turns as far as it must: a bent arm beats arms run into each other)
            // (a parallel arm off to one side leaves on that side)
            let key: Vec<f64> = (0..n)
                .map(|i| {
                    let off = net.nodes[seeds[i].node].at - centre;
                    let far = off + geom::dir(headings[i]) * (off.length() * 2.0 + 30.0);
                    geom::heading_of(far)
                })
                .collect();
            if !spread(&mut headings, &fixed, SPREAD_GAP, 25.0, &key) && !spread(&mut headings, &vec![false; n], SPREAD_GAP, 70.0, &key) {
                problems.push("arms closer than the junction object allows".to_string());
            }
        }
        // sorted clockwise; shifts: an arm's line runs through its own node
        let mut order: Vec<usize> = (0..n).collect();
        let shift_of = |i: usize, h: f64| -> f64 {
            if ring.is_some() || single || grp.radial {
                return 0.0;
            }
            let sh = (net.nodes[seeds[i].node].at - centre).dot(geom::right(h));
            if sh.abs() < 0.3 {
                0.0
            } else {
                sh
            }
        };
        let mut shifts: Vec<f64> = (0..n).map(|i| shift_of(i, headings[i])).collect();
        let node_shift = shifts.clone();
        order.sort_by(|a, b| geom::norm_deg(headings[*a]).total_cmp(&geom::norm_deg(headings[*b])).then(shifts[*a].total_cmp(&shifts[*b])).then(a.cmp(b)));
        // neighbours whose lines cross out along both (shifted towards each other) are pulled
        // back towards the centre until they cross there: crossed arms need endless reach
        if n >= 2 && shifts.iter().any(|s| *s != 0.0) {
            for _ in 0..6 {
                for k in 0..n {
                    let (a, b) = (order[k], order[(k + 1) % n]);
                    if a == b || (shifts[a] == 0.0 && shifts[b] == 0.0) {
                        continue;
                    }
                    let (da, db) = (geom::dir(headings[a]), geom::dir(headings[b]));
                    let (ra, rb) = (geom::right(headings[a]), geom::right(headings[b]));
                    // q·ra = sa, q·rb = sb
                    let det = ra.x * rb.y - ra.y * rb.x;
                    let far = if det.abs() < 1e-3 {
                        // (parallel: crossed if a lies right of b)
                        if (ra.dot(rb) > 0.0 && shifts[a] > shifts[b] + 0.5) || (ra.dot(rb) < 0.0 && shifts[a] > -shifts[b] + 0.5) { f64::INFINITY } else { 0.0 }
                    } else {
                        let q = V2::new((shifts[a] * rb.y - ra.y * shifts[b]) / det, (ra.x * shifts[b] - shifts[a] * rb.x) / det);
                        q.dot(da).min(q.dot(db))
                    };
                    // (and arms nearly in line, side by side, whose kerbs would meet far out:
                    // nearer in line)
                    let wide_gap = n >= 3 && cj::deflection(headings[a], headings[b]).abs() >= 8.0 && geom::norm_deg(headings[b] - headings[a]) >= 90.0;
                    let kerbs = geom::line_cross(ra * (shifts[a] + seeds[a].section.kerb_offset(1)), da, rb * (shifts[b] - seeds[b].section.kerb_offset(0)), db);
                    if wide_gap && far <= 2.0 && kerbs.is_some_and(|(ta, tb)| ta.max(tb) > KERB_FAR) {
                        // (each no further off its own node than its street can bend back)
                        let mut moved = false;
                        for x in [a, b] {
                            let mut sh = shifts[x] * 0.6;
                            if sh.abs() < 0.3 {
                                sh = 0.0;
                            }
                            if (sh - node_shift[x]).abs() <= self.len[seeds[x].street] * KERB_BEND + 1e-9 && sh != shifts[x] {
                                shifts[x] = sh;
                                moved = true;
                            }
                        }
                        if moved {
                            continue;
                        }
                    }
                    if far > 2.0 {
                        let f = if far.is_finite() { 2.0 / far } else { 0.0 };
                        shifts[a] *= f;
                        shifts[b] *= f;
                        if shifts[a].abs() < 0.3 {
                            shifts[a] = 0.0;
                        }
                        if shifts[b].abs() < 0.3 {
                            shifts[b] = 0.0;
                        }
                    }
                }
            }
        }
        // a fork: two arms within FORK_GAP of each other leave side by side, a short gore
        // between them (their kerbs part a couple of metres out, not where their lines would
        // have parted far out); the through road keeps its line, the other moves over
        let mut fork_at: Vec<bool> = vec![false; n];
        let mut fork_arm: Vec<bool> = vec![false; n];
        if fork && ring.is_none() && !grp.radial && n >= 3 {
            for k in 0..n {
                let (a, b) = (order[k], order[(k + 1) % n]);
                if fork_arm[a] || fork_arm[b] || geom::norm_deg(headings[b] - headings[a]) >= FORK_GAP {
                    continue;
                }
                let ra = seeds[a].section.kerb_offset(1);
                let lb = -seeds[b].section.kerb_offset(0);
                let (ha, hb) = (headings[a], headings[b]);
                let ta_at = |sa: f64, sb: f64| geom::line_cross(geom::right(ha) * (sa + ra), geom::dir(ha), geom::right(hb) * (sb + lb), geom::dir(hb)).map(|c| c.0);
                let (wa, wb) = match (fixed[a], fixed[b]) {
                    (true, false) => (0.0, 1.0),
                    (false, true) => (1.0, 0.0),
                    _ => (0.5, 0.5),
                };
                let (Some(t_0), Some(t_1)) = (ta_at(shifts[a], shifts[b]), ta_at(shifts[a] - wa, shifts[b] + wb)) else { continue };
                let slope = t_1 - t_0;
                if t_0 <= FORK_NOSE + 1.0 || slope > -0.05 {
                    continue;
                }
                // (the street must have room to come back to its own line beyond: arms
                // spread apart from much closer stay a plate)
                let real = geom::norm_deg(seeds[b].heading - seeds[a].heading);
                if real > 180.0 {
                    continue;
                }
                let room_a = if wa > 0.0 { self.len[seeds[a].street] * FORK_LEN / wa } else { f64::INFINITY };
                let room_b = if wb > 0.0 { self.len[seeds[b].street] * FORK_LEN / wb } else { f64::INFINITY };
                let u = ((FORK_NOSE - t_0) / slope).min(ra - lb + 2.0).min(FORK_MOVE).min(room_a.min(room_b) * real.to_radians().sin());
                if u < 0.5 {
                    continue;
                }
                shifts[a] -= u * wa;
                shifts[b] += u * wb;
                fork_at[k] = true;
                fork_arm[a] = true;
                fork_arm[b] = true;
            }
        }
        let forked = fork_at.iter().any(|f| *f);
        let fork_arm: Vec<bool> = order.iter().map(|&i| fork_arm[i]).collect();
        let t0: Vec<f64> = order.iter().map(|&i| if single { 0.0 } else { (net.nodes[seeds[i].node].at - centre).dot(geom::dir(headings[i])) }).collect();
        // control
        let signals = grp.nodes.iter().any(|nd| net.nodes[*nd].signals) || {
            let b = Bbox::of(&grp.nodes.iter().map(|nd| net.nodes[*nd].at).collect::<Vec<_>>()).grow(20.0);
            self.signal_grid.query(b).into_iter().any(|i| grp.nodes.iter().any(|nd| (self.signals[i] - net.nodes[*nd].at).length() <= 20.0))
        };
        let mut major = vec![false; n];
        let control = match grp.kind {
            GKind::Ring(_) | GKind::Mini => Control::Roundabout,
            GKind::Merge(_) => {
                if let Some(m) = merge {
                    for i in 0..n {
                        major[i] = seeds[i].street == m.main_in || seeds[i].street == m.main_out;
                    }
                }
                Control::Priority
            }
            _ if signals => Control::Lights,
            _ => match through {
                Some((i, k)) if 180.0 - geom::turn(headings[i], headings[k]).abs() < 35.0 => {
                    let pair = ranks[i].min(ranks[k]);
                    let rest = (0..n).filter(|m| *m != i && *m != k).map(|m| ranks[m]).max().unwrap_or(0);
                    if pair > rest {
                        major[i] = true;
                        major[k] = true;
                        Control::Priority
                    } else {
                        Control::Uncontrolled
                    }
                }
                _ => Control::Uncontrolled,
            },
        };
        // the arms as the junction object will have them
        let left_hand = self.input.left_hand;
        let region = self.input.region;
        let mut arms: Vec<Arm> = Vec::with_capacity(n);
        let mut carms: Vec<cj::CArm> = Vec::with_capacity(n);
        for &i in &order {
            let sd = &seeds[i];
            let sec = sd.section.clone();
            let (left, right) = (-sec.kerb_offset(0), sec.kerb_offset(1));
            let mouth = mouth_lanes(&sec, left_hand);
            arms.push(Arm {
                street: sd.street,
                at_end: sd.at_end,
                heading: geom::norm_deg(headings[i]),
                shift: shifts[i],
                reach: 0.0,
                corner: 0.0,
                crosswalk: false,
                stop_line: false,
                major: major[i],
                section: sec.clone(),
                kit: ArmKit::Plain,
                kit_short: false,
                slip: None,
                node: sd.node,
                need: 0.0,
            });
            carms.push(cj::CArm { heading: geom::norm_deg(headings[i]), shift: shifts[i], left, right, walk: (sec.sides[0].outside(), sec.sides[1].outside()), mouth, gate: Vec::new(), hold: None, taper: None, corner: 0.0, slip: None, crosswalk: false, stop_line: false });
        }
        let kinds: Vec<Kind> = order.iter().map(|&i| seeds[i].kind).collect();
        let links: Vec<bool> = order.iter().map(|&i| seeds[i].link).collect();
        // the ring
        let mut ring_layout: Option<RingLayout> = match grp.kind {
            GKind::Ring(_) => ring.map(|r| {
                let lanes = r.lanes.max(1);
                let width = lanes as f64 * if r.radius < 20.0 { 4.5 } else { 4.0 };
                let outer = r.radius + width / 2.0;
                let apron = if lanes > 1 {
                    0.0
                } else if outer <= 15.0 {
                    1.5
                } else if outer <= 20.0 {
                    2.0
                } else if pick(11) < 0.2 {
                    1.5
                } else {
                    0.0
                };
                RingLayout { radius: outer, width, lanes, flare: ((outer * 0.8).clamp(8.0, 15.0) * grp.scale).max(4.0), splitter: if outer < 15.0 { 2.0 } else if outer < 25.0 { 2.5 } else { 3.0 }, grass_island: outer - width > 8.0, flat: false, apron }
            }),
            GKind::Mini => {
                let wide = carms.iter().map(|a| a.right - a.left).fold(0.0, f64::max);
                let outer = if wide > 7.5 { 13.0 } else { 11.0 };
                Some(RingLayout { radius: outer, width: 7.5, lanes: 1, flare: 8.0, splitter: 0.0, grass_island: false, flat: true, apron: 0.0 })
            }
            _ => None,
        };
        // corners: by the roads' classes, smaller where the angle leaves no room
        let scale = grp.scale;
        for k in 0..n {
            let j = (k + 1) % n;
            let gap = geom::norm_deg(arms[j].heading - arms[k].heading);
            let mut r = corner_radius(kinds[k], kinds[j], region, geom::hash01(first as i64, (arms[k].street * 7 + arms[j].street) as i64, seed));
            if matches!(grp.kind, GKind::Merge(_)) || links[k] && links[j] {
                // (a slip road's nose: a small round; the outside of a merge: a long sweep)
                r = if gap < 60.0 { 1.0 } else { 25.0 };
            }
            if fork_at[k] {
                // (a fork's gore: a small round nose)
                r = 1.0;
            }
            let delta = cj::deflection(arms[k].heading, arms[j].heading).abs();
            if delta >= 8.0 && delta < 179.0 {
                let tan = (delta.to_radians() / 2.0).tan();
                let cap = (r * 1.3).max(8.0);
                if r * tan > cap {
                    r = (cap / tan).max(2.0f64.min(r));
                }
            }
            r *= scale;
            arms[k].corner = r;
            carms[k].corner = r;
        }
        // crosswalks and stop lines
        let node_crossing = grp.nodes.iter().any(|nd| net.nodes[*nd].crossing);
        for k in 0..n {
            let a = &mut arms[k];
            let plain = grp.plain_arms.contains(&(a.street, a.at_end));
            let class = kinds[k].class();
            a.stop_line = match control {
                Control::Lights => true,
                Control::Priority => !a.major && grp.kind != GKind::Mini && !matches!(grp.kind, GKind::Merge(_)),
                Control::Roundabout => true,
                Control::Uncontrolled => false,
            };
            if matches!(grp.kind, GKind::Merge(_)) {
                a.stop_line = false;
            }
            let wants = match control {
                _ if matches!(grp.kind, GKind::Merge(_)) => false,
                _ if kinds[k] == Kind::Motorway || links[k] && class == 0 && kinds[k] == Kind::Trunk => false,
                Control::Lights if class <= 1 => true,
                _ => {
                    (node_crossing && class <= 1) || self.crossing_near(a.street, a.at_end, 12.0 + 10.0 + t0[k].max(0.0) + ring_layout.as_ref().map(|r| r.radius + 8.0).unwrap_or(0.0))
                }
            };
            a.crosswalk = wants && !plain;
            carms[k].crosswalk = a.crosswalk;
            carms[k].stop_line = a.stop_line;
        }
        let plain_corner: Vec<f64> = carms.iter().map(|a| a.corner).collect();
        let caps: Vec<f64> = arms.iter().map(|a| grp.cap.get(&(a.street, a.at_end)).copied().unwrap_or(f64::INFINITY)).collect();
        // the arms' kits: pockets, refuges, slip lanes, a roundabout's splitters
        let mut ring_c = ring_layout.as_ref().map(|r| cj::CRing { radius: r.radius, flare: r.flare });
        if let Some(r) = &ring_layout {
            for k in 0..n {
                let two_way = carms[k].mouth.iter().any(|l| l.way == cj::Way::In) && carms[k].mouth.iter().any(|l| l.way == cj::Way::Out);
                if kinds[k].class() <= 1 && two_way && r.splitter > 0.0 && !grp.plain_arms.contains(&(arms[k].street, arms[k].at_end)) {
                    let lanes = cj::split_lanes(&carms[k].mouth, r.splitter);
                    if !lanes.is_empty() {
                        carms[k].gate = lanes;
                        carms[k].hold = Some(2.0);
                        carms[k].taper = Some((r.radius * 0.6).clamp(8.0, 16.0));
                        arms[k].kit = ArmKit::Splitter;
                    }
                }
                arms[k].corner = r.flare;
                carms[k].corner = r.flare;
            }
        } else if matches!(grp.kind, GKind::Plain) && !grp.no_kits && scale >= 0.99 {
            let p = (pick(3) * 6.0) as u64;
            for k in 0..n {
                if grp.plain_arms.contains(&(arms[k].street, arms[k].at_end)) || fork_arm[k] {
                    continue;
                }
                let a = &arms[k];
                let rw = a.section.roadway_width();
                let two_way = a.section.lanes_fwd > 0 && a.section.lanes_back > 0;
                let wide = rw >= 6.0 && two_way;
                let kit = match control {
                    _ if !wide => ArmKit::Plain,
                    Control::Lights if rw >= 6.5 || p % 3 != 0 => ArmKit::Pocket,
                    Control::Priority if a.major => match p % 3 {
                        0 => ArmKit::Pocket,
                        1 if a.crosswalk => ArmKit::Refuge,
                        _ => ArmKit::Plain,
                    },
                    _ if a.crosswalk && rw >= 7.0 && p % 2 == 0 => ArmKit::Refuge,
                    _ => ArmKit::Plain,
                };
                let short = self.len[a.street] < 250.0;
                let lanes = match kit {
                    ArmKit::Pocket => cj::pocket_lanes(&carms[k].mouth, 3.0),
                    ArmKit::Refuge => cj::split_lanes(&carms[k].mouth, 2.0),
                    _ => Vec::new(),
                };
                if lanes.is_empty() {
                    continue;
                }
                let (hold, taper) = match (kit, short) {
                    (ArmKit::Pocket, false) => (25.0, 20.0),
                    (ArmKit::Pocket, true) => (10.0, 10.0),
                    (_, false) => (6.0, 14.0),
                    (_, true) => (2.0, 8.0),
                };
                carms[k].gate = lanes;
                carms[k].hold = Some(hold);
                carms[k].taper = Some(taper);
                arms[k].kit = kit;
                arms[k].kit_short = short;
            }
            // slip lanes round square corners between two wide roads at lights
            if control == Control::Lights && p % 2 == 0 {
                for k in 0..n {
                    let j = (k + 1) % n;
                    let gap = geom::norm_deg(arms[j].heading - arms[k].heading);
                    let (pa, pb) = ((arms[k].street, arms[k].at_end), (arms[j].street, arms[j].at_end));
                    if (75.0..=105.0).contains(&gap) && arms[k].section.roadway_width() >= 6.5 && arms[j].section.roadway_width() >= 6.5 && !grp.plain_arms.contains(&pa) && !grp.plain_arms.contains(&pb) {
                        arms[k].slip = Some(4.0);
                        carms[k].slip = Some(4.0);
                        let r = (arms[k].corner * 2.0).max(15.0);
                        arms[k].corner = r;
                        carms[k].corner = r;
                    }
                }
            }
        }
        // the plan: what each arm needs
        let mut plan = cj::plan(&carms, ring_c.as_ref());
        if ring_c.is_some() {
            // (arms too close round the ring — no corner fits between them, or their roadways
            // still overlap where the corners leave them: spread them, they stay radial;
            // past 25° a bigger ring)
            let orig: Vec<f64> = carms.iter().map(|a| a.heading).collect();
            let r0 = ring_c.map(|r| r.radius).unwrap_or(0.0);
            let mut dropped = false;
            for _ in 0..400 {
                let rc = ring_c.unwrap();
                let mut bad: Vec<usize> = (0..n)
                    .filter(|&k| {
                        let j = (k + 1) % n;
                        let (a, b) = (&carms[k], &carms[j]);
                        let (ra, lb) = (plan.arms[k].gate_kerb.1, plan.arms[j].gate_kerb.0);
                        let Some(bend) = cj::ring_bend(a, ra, b, lb, &rc) else { return n > 1 };
                        match geom::line_cross(a.at(0.0, ra.max(a.right)), a.dir(), b.at(0.0, lb.min(b.left)), b.dir()) {
                            Some((ta, tb)) if ta > 0.0 && tb > 0.0 => bend.ta < ta + 0.5 || bend.tb < tb + 0.5,
                            _ => false,
                        }
                    })
                    .collect();
                let mut grow = false;
                if bad.is_empty() {
                    let reach = reach_of(&carms, &plan, &t0, ring_layout.as_ref(), &arms, 0.0, &caps);
                    if plan.problems.is_empty() && !cj::self_crosses(&cj::roadway(&carms, &plan, &reach)) {
                        break;
                    }
                    grow = true;
                    bad.clear();
                }
                let mut hs: Vec<f64> = carms.iter().map(|a| a.heading).collect();
                for &k in &bad {
                    let j = (k + 1) % n;
                    let room = |i: usize, d: f64| geom::turn(orig[i], hs[i] + d).abs() <= 20.0;
                    let gap_k = geom::norm_deg(hs[k] - hs[(k + n - 1) % n]);
                    let gap_j = geom::norm_deg(hs[(j + 1) % n] - hs[j]);
                    let gap = geom::norm_deg(hs[j] - hs[k]);
                    if room(k, -0.5) && room(j, 0.5) && gap_k > gap + 1.0 && gap_j > gap + 1.0 {
                        hs[k] -= 0.5;
                        hs[j] += 0.5;
                    } else {
                        grow = true;
                    }
                }
                if grow {
                    let (Some(rc), Some(rl)) = (ring_c.as_mut(), ring_layout.as_mut()) else { break };
                    if rc.radius > r0 * if dropped { 2.5 } else { 1.5 } {
                        if dropped {
                            break;
                        }
                        // (as big as it goes: no splitter islands then)
                        dropped = true;
                        for k in 0..n {
                            carms[k].gate.clear();
                            carms[k].hold = None;
                            carms[k].taper = None;
                            arms[k].kit = ArmKit::Plain;
                        }
                    } else {
                        rc.radius += 1.0;
                        rl.radius = rc.radius;
                    }
                    let big = rc.radius;
                    for k in 0..n {
                        if arms[k].kit == ArmKit::Splitter {
                            carms[k].taper = Some((big * 0.6).clamp(8.0, 16.0));
                        }
                    }
                }
                for (k, a) in carms.iter_mut().enumerate() {
                    a.heading = geom::norm_deg(hs[k]);
                    arms[k].heading = a.heading;
                }
                plan = cj::plan(&carms, ring_c.as_ref());
            }
            if let Some(rc) = ring_c {
                if rc.radius > r0 + 1e-9 {
                    problems.push(format!("the ring made {:.1} m bigger for its arms", rc.radius - r0));
                }
            }
        }
        if ring_c.is_none() {
            // (a kerb round a corner running into another arm's roadway — two arms side by
            // side whose kerb lines meet behind the centre: a rounder corner keeps it out)
            // (an arm's strip counts from where its own kerbs begin, or right from the centre
            // where a road runs straight through it, as narrow as the narrower of the two)
            let through: Vec<Option<usize>> = (0..n).map(|m| (0..n).filter(|o| *o != m).find(|o| geom::turn(carms[m].heading, carms[*o].heading).abs() > 165.0)).collect();
            for _ in 0..if n > 2 { 8 } else { 0 } {
                let intrudes = |q: V2| {
                    (0..n).any(|m| {
                        let a = &carms[m];
                        let t = q.dot(a.dir());
                        let x = q.dot(a.right_v()) - a.shift;
                        let gk = plan.arms[m].gate_kerb;
                        let (mut lo, mut hi) = (a.left.max(gk.0), a.right.min(gk.1));
                        let from = match through[m] {
                            Some(o) => {
                                let b = &carms[o];
                                // (the other's kerbs seen from this arm: mirrored)
                                lo = lo.max(-b.right - b.shift - a.shift);
                                hi = hi.min(-b.left - b.shift - a.shift);
                                -0.01
                            }
                            None => plan.arms[m].corner_t.0.min(plan.arms[m].corner_t.1),
                        };
                        t > from && t < plan.arms[m].need && x > lo + 0.05 && x < hi - 0.05
                    })
                };
                let grow: Vec<usize> = (0..n.min(plan.bends.len())).filter(|k| !plan.bends[*k].straight && plan.bends[*k].pts.iter().any(|q| intrudes(*q))).collect();
                if grow.is_empty() {
                    break;
                }
                let before: Vec<f64> = carms.iter().map(|a| a.corner).collect();
                for k in grow {
                    carms[k].corner = (carms[k].corner.max(1.0) * 1.6).min(60.0);
                }
                let next = cj::plan(&carms, ring_c.as_ref());
                if next.bends.iter().zip(&plan.bends).any(|(b, o)| (b.straight && !o.straight) || b.ta.max(b.tb) > 40.0) {
                    // (no rounder: it would no longer be a round corner)
                    for (a, r) in carms.iter_mut().zip(before) {
                        a.corner = r;
                    }
                    problems.push("a corner's kerb runs into another arm's roadway".to_string());
                    break;
                }
                plan = next;
                for k in 0..n {
                    arms[k].corner = carms[k].corner;
                }
            }
        }
        // slip lanes only where their island has room
        let mut changed = false;
        for k in 0..n {
            if let Some(w) = carms[k].slip {
                if !cj::slip_fits(&carms, &plan, k, w) {
                    carms[k].slip = None;
                    arms[k].slip = None;
                    carms[k].corner = plain_corner[k];
                    arms[k].corner = plain_corner[k];
                    changed = true;
                }
            }
        }
        if changed {
            plan = cj::plan(&carms, ring_c.as_ref());
        }
        // the reach: past the plan's need, clear of the other arms' bands, past its own node;
        // the roadway's outline must not cross itself (else: no kits, smaller corners, longer)
        let mut extra = 0.0;
        let mut attempt = 0;
        let reach = loop {
            // (held short arms let go when the roadway would cross itself)
            let free = vec![f64::INFINITY; n];
            let reach = reach_of(&carms, &plan, &t0, ring_layout.as_ref(), &arms, extra, if attempt < 2 { &caps } else { &free });
            let road = cj::roadway(&carms, &plan, &reach);
            if !cj::self_crosses(&road) {
                break reach;
            }
            attempt += 1;
            if attempt > 8 {
                problems.push("the roadway's outline crosses itself".to_string());
                break reach;
            }
            let kits = (0..n).any(|k| !carms[k].gate.is_empty());
            if attempt <= 1 && kits {
                for k in 0..n {
                    carms[k].gate.clear();
                    carms[k].hold = None;
                    carms[k].taper = None;
                    arms[k].kit = ArmKit::Plain;
                    arms[k].kit_short = false;
                }
            } else if attempt <= 4 && ring_c.is_none() {
                for k in 0..n {
                    carms[k].corner *= 0.7;
                    arms[k].corner = carms[k].corner;
                }
            } else {
                extra += 3.0;
            }
            plan = cj::plan(&carms, ring_c.as_ref());
        };
        let plan_bad = !plan.problems.is_empty() || !cj::triangulates(&cj::roadway(&carms, &plan, &reach));
        problems.extend(plan.problems.iter().cloned());
        for k in 0..n {
            if reach[k] > 80.0 {
                problems.push(format!("arm {k} reaches {:.0} m", reach[k]));
            }
            arms[k].reach = reach[k];
            arms[k].need = plan.arms[k].need;
        }
        // the outline: round every corner, sidewalks included
        let mut outline: Vec<V2> = Vec::new();
        // (a corner gone wild between nearly parallel arms is left out, not drawn kilometres off)
        let lim = reach.iter().cloned().fold(0.0, f64::max) + carms.iter().map(|a| a.shift.abs() + a.right.max(-a.left)).fold(0.0, f64::max) + 30.0;
        for k in 0..n {
            let j = (k + 1) % n;
            let (a, b) = (&carms[k], &carms[j]);
            let bend = &plan.bends[k];
            let (ga, gb) = (plan.arms[k].gate_kerb, plan.arms[j].gate_kerb);
            let mut kerb: Vec<V2> = vec![a.at(reach[k], a.right)];
            if bend.ta < reach[k] {
                kerb.push(a.at(bend.ta.max(0.0).min(reach[k]), ga.1));
            }
            if bend.pts.iter().all(|q| q.length() < lim) {
                kerb.extend(bend.pts.iter().copied());
            } else {
                problems.push(format!("corner {k} is out of shape"));
            }
            if bend.tb < reach[j] {
                kerb.push(b.at(bend.tb.max(0.0).min(reach[j]), gb.0));
            }
            kerb.push(b.at(reach[j], b.left));
            dedup(&mut kerb);
            let (wa, wb) = if grp.bare { (0.0, 0.0) } else { (a.walk.1, b.walk.0) };
            let outer = offset_outward(&kerb, wa, wb);
            outline.extend(outer.into_iter().map(|p| p + centre));
        }
        dedup(&mut outline);
        unloop(&mut outline);
        let kind = match grp.kind {
            GKind::Plain => JunctionKind::Plain,
            GKind::Complex => JunctionKind::Complex,
            GKind::Ring(_) => JunctionKind::Roundabout,
            GKind::Mini => JunctionKind::MiniRoundabout,
            GKind::Merge(_) => JunctionKind::Merge,
        };
        let j = Junction { centre, nodes: grp.nodes.clone(), arms, kind, control, ring: ring_layout, outline };
        let mut bbox = Bbox::of(&j.outline);
        for a in &j.arms {
            bbox = bbox.union(&Bbox::of(&[j.centre + a.at(a.reach, 0.0)]));
        }
        (Built { plan_bad, j, t0, bbox, problems }, forked)
    }

    /// Is there a crossing on the street within `over` metres of this end?
    fn crossing_near(&self, s: usize, at_end: bool, over: f64) -> bool {
        let line = self.out_line(s, at_end);
        if line.len() < 2 {
            return false;
        }
        let near = geom::sub(&line, 0.0, over);
        if near.len() < 2 {
            return false;
        }
        let sec = self.sections.get(s);
        let half = sec.map(|x| x.kerb_offset(0).max(x.kerb_offset(1))).unwrap_or(4.0) + 1.5;
        let b = Bbox::of(&near).grow(half);
        self.crossing_grid.query(b).into_iter().any(|i| geom::dist_to_line(&near, self.crossings[i]) <= half)
    }

    fn finish(mut self) -> Layout {
        // (never a junction the app could not build: merges whose plan fails undone)
        for _ in 0..200 {
            let mut any = false;
            for g in 0..self.groups.len() {
                if !self.groups[g].alive {
                    continue;
                }
                if self.built[g].is_none() {
                    self.built[g] = Some(self.build(g));
                }
                if self.built[g].as_ref().is_some_and(|b| b.plan_bad) && self.groups[g].nodes.len() > 1 && !self.groups[g].radial && !matches!(self.groups[g].kind, GKind::Ring(_)) {
                    self.groups[g].radial = true;
                    self.dirty(g);
                    any = true;
                } else if self.built[g].as_ref().is_some_and(|b| b.plan_bad) && self.unmerge(g) {
                    self.notes.push("junction: a merged junction split again: as one its plan fails".to_string());
                    any = true;
                }
            }
            if !any {
                break;
            }
        }
        let mut layout = Layout { ends: vec![[EndAt::DeadEnd; 2]; self.net.streets.len()], ..Default::default() };
        // the junctions, in the order of their first nodes
        let mut alive: Vec<usize> = (0..self.groups.len()).filter(|g| self.groups[*g].alive).collect();
        alive.sort_by_key(|g| self.groups[*g].nodes[0]);
        for g in alive {
            if self.built[g].is_none() {
                self.built[g] = Some(self.build(g));
            }
            let b = self.built[g].take().unwrap();
            if b.j.arms.len() < 2 && !matches!(self.groups[g].kind, GKind::Ring(_)) {
                // (fewer than two arms left: its streets join or end there)
                for &nd in &self.groups[g].nodes {
                    self.group_of[nd] = None;
                }
                continue;
            }
            for p in &b.problems {
                let c = b.j.centre;
                layout.notes.push(format!("junction at ({:.0}, {:.0}): {p}", c.x, c.y));
            }
            let ji = layout.junctions.len();
            for (k, a) in b.j.arms.iter().enumerate() {
                layout.ends[a.street][a.at_end as usize] = EndAt::Junction { junction: ji, arm: k };
            }
            for &nd in &self.groups[g].nodes {
                self.group_of[nd] = Some(usize::MAX - ji);
            }
            layout.junctions.push(b.j);
        }
        // the other ends: joined, dead, off the map
        for node in 0..self.net.nodes.len() {
            if self.group_of[node].is_some() {
                continue;
            }
            let here: Vec<(usize, bool)> = self.inc[node].iter().copied().filter(|(s, _)| !self.absorbed.contains(s) && self.net.streets[*s].ring.is_none()).collect();
            match here.len() {
                0 => {}
                1 => {
                    let (s, e) = here[0];
                    layout.ends[s][e as usize] = if self.net.nodes[node].map_edge { EndAt::MapEdge } else { EndAt::DeadEnd };
                }
                2 => {
                    let ((s0, e0), (s1, e1)) = (here[0], here[1]);
                    layout.ends[s0][e0 as usize] = EndAt::Joined { street: s1, at_end: e1 };
                    layout.ends[s1][e1 as usize] = EndAt::Joined { street: s0, at_end: e0 };
                }
                _ => {
                    // (a node of three or more no junction stands for: should not happen)
                    for (s, e) in here {
                        layout.ends[s][e as usize] = if self.net.nodes[node].map_edge { EndAt::MapEdge } else { EndAt::DeadEnd };
                    }
                    layout.notes.push(format!("junction: node {node} of several streets has no junction"));
                }
            }
        }
        for (s, st) in self.net.streets.iter().enumerate() {
            if st.ring.is_some() || self.absorbed.contains(&s) {
                layout.ends[s] = [EndAt::DeadEnd; 2];
            }
        }
        layout.absorbed = self.absorbed.iter().copied().collect();
        layout.notes.extend(self.notes);
        layout
    }
}

// ------------------------------------------------------------------------------------------
// Helpers.
// ------------------------------------------------------------------------------------------

/// Where a point lies along a polyline (m), past its ends counted on along their lines.
fn along_line(axis: &[V2], len: f64, p: V2) -> f64 {
    let (t, _) = geom::project(axis, p);
    if t <= 1e-6 {
        let (q, d) = geom::point_at(axis, 0.0);
        (p - q).dot(d).min(0.0)
    } else if t >= len - 1e-6 {
        let (q, d) = geom::point_at(axis, len);
        len + (p - q).dot(d).max(0.0)
    } else {
        t
    }
}

/// The street's own heading (from → to) about `t` along it, over ±8 m.
fn way_at(axis: &[V2], len: f64, t: f64) -> f64 {
    let t = t.clamp(0.0, len);
    let (a, b) = ((t - 8.0).max(0.0), (t + 8.0).min(len));
    let (p, q) = (geom::point_at(axis, a).0, geom::point_at(axis, b).0);
    if (q - p).length() < 1e-6 {
        geom::heading_of(geom::point_at(axis, t).1)
    } else {
        geom::heading_of(q - p)
    }
}

/// How far each arm must reach: past the plan's need (+ a margin), past its own node, a
/// roundabout's arms past the ring and its flares, and every arm's band (roadway and
/// sidewalks) clear of every other's beyond their reaches.
fn reach_of(carms: &[cj::CArm], plan: &cj::Plan, t0: &[f64], ring: Option<&RingLayout>, arms: &[Arm], extra: f64, cap: &[f64]) -> Vec<f64> {
    let n = carms.len();
    let mut reach: Vec<f64> = plan.arms.iter().map(|p| p.need + REACH_MARGIN + extra).collect();
    for k in 0..n {
        reach[k] = reach[k].max(t0[k] + 1.0);
        if let Some(r) = ring {
            let cw = if arms[k].crosswalk { CROSSWALK_W + 1.0 } else { 0.0 };
            reach[k] = reach[k].max(r.radius + 3.0 + cw);
        }
    }
    let edge = |a: &cj::CArm, side: usize| -> f64 {
        // (the band's edge: sidewalks out, the roadway with a quarter metre at least)
        if side == 0 {
            -((a.walk.0 - a.left).max(0.25 - a.left))
        } else {
            (a.right + a.walk.1).max(a.right + 0.25)
        }
    };
    for k in 0..n {
        for m in 0..n {
            if m == k {
                continue;
            }
            let (a, b) = (&carms[k], &carms[m]);
            let g = geom::norm_deg(b.heading - a.heading);
            if !(0.5..359.5).contains(&g) || (g - 180.0).abs() < 0.5 {
                continue;
            }
            // b clockwise of a within 180°: a's right edge against b's left edge (else the
            // other way round); where they cross in front of both, both reach past it
            let (xa, xb) = if g < 180.0 { (edge(a, 1) + BAND_CLEAR, edge(b, 0) - BAND_CLEAR) } else { (edge(a, 0) - BAND_CLEAR, edge(b, 1) + BAND_CLEAR) };
            if let Some((ta, tb)) = geom::line_cross(a.at(0.0, xa), a.dir(), b.at(0.0, xb), b.dir()) {
                // (arms all but side by side cross far away: no reach parts them)
                if tb > 0.0 && ta > 0.0 && ta < 120.0 {
                    reach[k] = reach[k].max(ta);
                }
            }
        }
    }
    // (and what that leaves overlapping, pushed apart)
    let rect = |k: usize, r: f64| -> Vec<V2> {
        let a = &carms[k];
        let (l, rr) = (edge(a, 0), edge(a, 1));
        vec![a.at(r, l), a.at(r + 200.0, l), a.at(r + 200.0, rr), a.at(r, rr)]
    };
    for k in 0..n {
        for m in k + 1..n {
            let (rk, rm) = (reach[k], reach[m]);
            let mut guard = 0;
            while rings_overlap(&rect(k, reach[k]), &rect(m, reach[m])) {
                if guard >= 30 {
                    (reach[k], reach[m]) = (rk, rm);
                    break;
                }
                reach[k] += 1.0;
                reach[m] += 1.0;
                guard += 1;
            }
        }
    }
    // (an arm held short for its street: no shorter than the plan needs)
    for k in 0..n {
        if cap[k].is_finite() {
            reach[k] = reach[k].min(cap[k]).max(plan.arms[k].need + REACH_MARGIN);
        }
    }
    reach
}

/// The car lanes of a section seen looking out along an arm (x right of its middle): the
/// lanes going out keep to the side traffic keeps to.
fn mouth_lanes(sec: &Section, left_hand: bool) -> Vec<cj::Lane> {
    let w = sec.lane_width;
    let mut out = Vec::new();
    let mut x = -sec.kerb_offset(0) + sec.sides[0].shoulder;
    let (first, second) = if left_hand { ((sec.lanes_fwd, cj::Way::Out), (sec.lanes_back, cj::Way::In)) } else { ((sec.lanes_back, cj::Way::In), (sec.lanes_fwd, cj::Way::Out)) };
    for _ in 0..first.0 {
        out.push(cj::Lane { x: x + w / 2.0, width: w, way: first.1 });
        x += w;
    }
    if first.0 > 0 && second.0 > 0 {
        x += sec.median_width;
    }
    for _ in 0..second.0 {
        out.push(cj::Lane { x: x + w / 2.0, width: w, way: second.1 });
        x += w;
    }
    out
}

/// The kerb radius round a corner between roads of these kinds.
pub fn corner_radius(a: Kind, b: Kind, region: Region, h: f64) -> f64 {
    let (ca, cb) = (a.class(), b.class());
    let small = |k: Kind| matches!(k, Kind::LivingStreet | Kind::Track);
    let base = if ca >= 2 || cb >= 2 {
        5.0 + h
    } else if small(a) || small(b) {
        6.0
    } else if ca == 0 && cb == 0 {
        12.0 + 3.0 * h
    } else if ca == 0 || cb == 0 {
        10.0
    } else {
        8.0
    };
    base * match region {
        Region::PostSoviet => 1.15,
        Region::NorthAmerica => 1.1,
        Region::SouthernEurope | Region::British => 0.9,
        _ => 1.0,
    }
}

/// The heading a street leaves its node with, read over its first 10–25 m (not its first
/// OSM segment), up to a sharp bend; over less than half of it when its other end is a
/// junction too.
pub fn robust_heading(line: &[V2], far_junction: bool) -> f64 {
    let total = geom::length(line);
    if line.len() < 2 || total < 1e-6 {
        return 0.0;
    }
    let mut lmax = if far_junction { (total * 0.5).max(total.min(8.0)) } else { total };
    lmax = lmax.min(25.0);
    let near_at = lmax.min(6.0);
    let near = (geom::point_at(line, near_at).0 - line[0]).normalize_or(V2::Y);
    // (a sharp bend further on: read up to it only)
    let mut s = 0.0;
    for w in line.windows(2) {
        let l = (w[1] - w[0]).length();
        if l > 1e-6 && s > near_at {
            let d = (w[1] - w[0]) / l;
            if d.dot(near) < 35f64.to_radians().cos() {
                lmax = lmax.min(s.max(near_at.min(8.0)));
                break;
            }
        }
        s += l;
        if s > lmax {
            break;
        }
    }
    let lo = lmax.min(4.0);
    let mut sum = V2::ZERO;
    let steps = ((lmax - lo) / 1.0).ceil().max(1.0) as usize;
    for k in 0..=steps {
        let at = lo + (lmax - lo) * k as f64 / steps as f64;
        let v = geom::point_at(line, at).0 - line[0];
        if v.length() > 1e-6 {
            // (further points count more: their direction is less noisy)
            sum += v.normalize() * at;
        }
    }
    if sum.length() < 1e-9 {
        return geom::heading_of(line[line.len() - 1] - line[0]);
    }
    geom::heading_of(sum)
}

/// A roundabout's arm: straight out from the centre through where its street crosses the
/// ring's outer edge (its line, which `streets` ran to the centre).
fn radial_heading(line: &[V2], centre: V2, radius: f64) -> f64 {
    let total = geom::length(line);
    let at = (radius + 6.0).min(total * 0.8);
    let p = geom::point_at(line, at).0;
    let v = p - centre;
    if v.length() < 0.5 {
        return robust_heading(line, false);
    }
    geom::heading_of(v)
}

/// The pair of arms going on most nearly straight through (within 35°): the merge's main
/// road when there is one, else the highest ranked, widest, straightest.
fn through_pair(h: &[f64], rank: &[u8], width: &[f64], main: Option<(usize, usize)>, streets: &[usize]) -> Option<(usize, usize)> {
    let n = h.len();
    let mut best: Option<(usize, usize, f64)> = None;
    for i in 0..n {
        for k in i + 1..n {
            let off = 180.0 - geom::turn(h[i], h[k]).abs();
            if off > 35.0 {
                continue;
            }
            let is_main = main.is_some_and(|(a, b)| (streets[i] == a && streets[k] == b) || (streets[i] == b && streets[k] == a));
            let score = off - 20.0 * rank[i].min(rank[k]) as f64 - 2.0 * width[i].min(width[k]) - if is_main { 1000.0 } else { 0.0 };
            if best.is_none_or(|b| score < b.2) {
                best = Some((i, k, score));
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

/// Neighbouring headings spread to `gap` degrees at least (the `fixed` ones kept, the
/// others turned at most 25°); false when that cannot be done.
fn spread(h: &mut [f64], fixed: &[bool], gap: f64, max_turn: f64, key: &[f64]) -> bool {
    let n = h.len();
    if n < 2 {
        return true;
    }
    if n as f64 * gap > 360.0 {
        return false;
    }
    let orig: Vec<f64> = h.to_vec();
    let mut order: Vec<usize> = (0..n).collect();
    // (in the order the arms really leave in: side by side ones by which side they lie on)
    order.sort_by(|a, b| geom::norm_deg(key[*a]).total_cmp(&geom::norm_deg(key[*b])).then(a.cmp(b)));
    let mut v: Vec<f64> = vec![geom::norm_deg(h[order[0]])];
    for k in 1..n {
        // (on round clockwise; a little back where side by side arms lie the other way)
        let d = geom::norm_deg(h[order[k]] - h[order[k - 1]]);
        let prev = v[k - 1];
        v.push(prev + if d > 270.0 { d - 360.0 } else { d });
    }
    for _ in 0..400 {
        let mut done = true;
        for i in 0..n {
            let (a, b) = (i, (i + 1) % n);
            let space = v[b] - v[a] + if b == 0 { 360.0 } else { 0.0 };
            if space < gap - 1e-6 {
                let need = gap - space;
                let (fa, fb) = (fixed[order[a]], fixed[order[b]]);
                match (fa, fb) {
                    (true, true) => {}
                    (true, false) => v[b] += need,
                    (false, true) => v[a] -= need,
                    (false, false) => {
                        v[a] -= need * 0.5;
                        v[b] += need * 0.5;
                    }
                }
                done = false;
            }
        }
        if done {
            break;
        }
    }
    let mut ok = true;
    for (k, &i) in order.iter().enumerate() {
        let turned = geom::turn(orig[i], v[k]).abs();
        if turned > max_turn {
            ok = false;
        }
        h[i] = geom::norm_deg(v[k]);
    }
    // (check the result)
    let mut s: Vec<f64> = h.iter().map(|x| geom::norm_deg(*x)).collect();
    s.sort_by(|a, b| a.total_cmp(b));
    for i in 0..n {
        let space = if i + 1 < n { s[i + 1] - s[i] } else { s[0] + 360.0 - s[i] };
        if space < gap - 0.01 {
            ok = false;
        }
    }
    if !ok {
        h.copy_from_slice(&orig);
        return false;
    }
    true
}

fn dedup(p: &mut Vec<V2>) {
    p.dedup_by(|a, b| (*a - *b).length() < 1e-6);
    while p.len() > 2 && (p[0] - p[p.len() - 1]).length() < 1e-6 {
        p.pop();
    }
}

/// A kerb line moved outward (to the left of its way: it runs in along one arm and out along
/// the next) by a width going from `wa` to `wb` along it.
fn offset_outward(kerb: &[V2], wa: f64, wb: f64) -> Vec<V2> {
    let m = kerb.len();
    if m < 2 || (wa < 0.01 && wb < 0.01) {
        return kerb.to_vec();
    }
    let total = geom::length(kerb).max(1e-9);
    let left = |a: V2, b: V2| {
        let t = (b - a).normalize_or(V2::Y);
        V2::new(-t.y, t.x)
    };
    let mut s = 0.0;
    let mut out = Vec::with_capacity(m);
    for i in 0..m {
        if i > 0 {
            s += (kerb[i] - kerb[i - 1]).length();
        }
        let w = wa + (wb - wa) * (s / total);
        let nrm = if i == 0 {
            left(kerb[0], kerb[1])
        } else if i == m - 1 {
            left(kerb[m - 2], kerb[m - 1])
        } else {
            let (n0, n1) = (left(kerb[i - 1], kerb[i]), left(kerb[i], kerb[i + 1]));
            let mm = (n0 + n1).normalize_or(n0);
            mm / mm.dot(n0).max(0.5)
        };
        out.push(kerb[i] + nrm * w);
    }
    unloop(&mut out);
    out
}

/// Small loops cut out of a line (where an offset folds round a corner tighter than it).
fn unloop(p: &mut Vec<V2>) {
    let mut i = 0;
    while i + 3 < p.len() {
        let mut cut = None;
        for k in (i + 2..p.len() - 1).take(60).rev() {
            if let Some((t, _)) = geom::seg_cross(p[i], p[i + 1], p[k], p[k + 1]) {
                cut = Some((k, p[i] + (p[i + 1] - p[i]) * t));
                break;
            }
        }
        if let Some((k, x)) = cut {
            p.splice(i + 1..=k, [x]);
        }
        i += 1;
    }
}

/// Do two rings (polygons) overlap: an edge of one crossing the other's, or one inside the
/// other?
fn rings_overlap(a: &[V2], b: &[V2]) -> bool {
    if a.len() < 3 || b.len() < 3 {
        return false;
    }
    let (ba, bb) = (Bbox::of(a), Bbox::of(b));
    if !ba.overlaps(&bb) {
        return false;
    }
    // (the edges of both, swept along x)
    let mut edges: Vec<(f64, f64, bool, V2, V2)> = Vec::with_capacity(a.len() + b.len());
    for (ring, which) in [(a, false), (b, true)] {
        let n = ring.len();
        for i in 0..n {
            let (p, q) = (ring[i], ring[(i + 1) % n]);
            let bx = Bbox::of(&[p, q]);
            if bx.overlaps(&ba) && bx.overlaps(&bb) {
                edges.push((bx.min.x, bx.max.x, which, p, q));
            }
        }
    }
    edges.sort_by(|x, y| x.0.total_cmp(&y.0));
    for i in 0..edges.len() {
        let (_, hi, wi, p, q) = edges[i];
        for e in &edges[i + 1..] {
            if e.0 > hi {
                break;
            }
            if e.2 == wi {
                continue;
            }
            if let Some((t, u)) = geom::seg_cross(p, q, e.3, e.4) {
                if t > 1e-6 && t < 1.0 - 1e-6 && u > 1e-6 && u < 1.0 - 1e-6 {
                    return true;
                }
            }
        }
    }
    geom::inside(b, a[0]) || geom::inside(a, b[0])
}

#[doc(hidden)]
pub mod testing {
    //! For tests: the outline overlap test and the plan mirror.
    pub use super::cj;
    pub fn rings_overlap(a: &[crate::geom::V2], b: &[crate::geom::V2]) -> bool {
        super::rings_overlap(a, b)
    }
    pub fn robust_heading(line: &[crate::geom::V2], far: bool) -> f64 {
        super::robust_heading(line, far)
    }
    /// The junction object's plan of a laid junction rebuilt from its arms alone (as the app
    /// would build it), and what is wrong with it: its own problems, and a roadway that does
    /// not cut into triangles.
    pub fn plan_problems(j: &super::Junction, left_hand: bool) -> Vec<String> {
        use super::ArmKit;
        let ring = j.ring.as_ref().map(|r| cj::CRing { radius: r.radius, flare: r.flare });
        let carms: Vec<cj::CArm> = j
            .arms
            .iter()
            .map(|a| {
                let sec = &a.section;
                let mouth = super::mouth_lanes(sec, left_hand);
                let (gate, hold, taper) = match (a.kit, a.kit_short, &j.ring) {
                    (ArmKit::Splitter, _, Some(r)) => (cj::split_lanes(&mouth, r.splitter), Some(2.0), Some((r.radius * 0.6).clamp(8.0, 16.0))),
                    (ArmKit::Pocket, short, _) => (cj::pocket_lanes(&mouth, 3.0), Some(if short { 10.0 } else { 25.0 }), Some(if short { 10.0 } else { 20.0 })),
                    (ArmKit::Refuge, short, _) => (cj::split_lanes(&mouth, 2.0), Some(if short { 2.0 } else { 6.0 }), Some(if short { 8.0 } else { 14.0 })),
                    _ => (Vec::new(), None, None),
                };
                cj::CArm { heading: a.heading, shift: a.shift, left: -sec.kerb_offset(0), right: sec.kerb_offset(1), walk: (sec.sides[0].outside(), sec.sides[1].outside()), mouth, gate, hold, taper, corner: a.corner, slip: a.slip, crosswalk: a.crosswalk, stop_line: a.stop_line }
            })
            .collect();
        let plan = cj::plan(&carms, ring.as_ref());
        let mut out = plan.problems.clone();
        let reach: Vec<f64> = j.arms.iter().map(|a| a.reach).collect();
        if !cj::triangulates(&cj::roadway(&carms, &plan, &reach)) {
            out.push("the roadway does not cut into triangles".into());
        }
        out
    }

    /// The car lanes of an arm's section as the plan mirror lays them out.
    pub fn mouth_lanes(sec: &crate::section::Section, left_hand: bool) -> Vec<cj::Lane> {
        super::mouth_lanes(sec, left_hand)
    }
}
