//! Roofs on a footprint, as OSM's `roof:shape` names them.
//!
//! - On a convex footprint every planar roof (hipped, pyramidal, half-hipped, mansard, and
//!   the profile roofs too) is the lower envelope of a few planes: each face is the footprint
//!   cut by the half-planes where its plane is the lowest. Exact, and each face one polygon.
//! - Profile roofs (gabled, saltbox, gambrel, round, skillion) on any footprint, courtyards
//!   too: the height follows a profile across one axis (blosm's way), the footprint cut into
//!   triangles along the profile's breaks and gathered back into faces.
//! - Hipped roofs on any other footprint: the straight skeleton ([`super::skeleton`]).
//! - Domes and onions: rings of the footprint drawn in towards its middle.
//! - Flat roofs: a parapet round a flat top.
//!
//! What cannot be made one way falls back to the next (a hipped roof whose skeleton fails
//! becomes a gabled one), so every footprint gets a roof.

use glam::{DVec2, DVec3};

use super::poly;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Flat,
    Gabled,
    Hipped,
    HalfHipped,
    Pyramidal,
    Skillion,
    Gambrel,
    Saltbox,
    Round,
    Mansard,
    Dome,
    Onion,
}

impl Shape {
    /// From OSM's `roof:shape` (None: not one known).
    pub fn from_osm(s: &str) -> Option<Shape> {
        Some(match s.trim() {
            "flat" => Shape::Flat,
            "gabled" | "double_saltbox" | "quadruple_saltbox" | "crosspitched" | "sawtooth" => Shape::Gabled,
            "hipped" | "side_hipped" => Shape::Hipped,
            "half-hipped" | "half_hipped" => Shape::HalfHipped,
            "pyramidal" | "cone" => Shape::Pyramidal,
            "skillion" | "lean_to" => Shape::Skillion,
            "gambrel" => Shape::Gambrel,
            "saltbox" => Shape::Saltbox,
            "round" | "barrel" => Shape::Round,
            "mansard" => Shape::Mansard,
            "dome" => Shape::Dome,
            "onion" => Shape::Onion,
            _ => return None,
        })
    }

    pub fn code(self) -> u8 {
        self as u8
    }
}

/// What a roof face is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Roof,
    /// A parapet's top and inner side.
    Concrete,
}

#[derive(Clone, Debug)]
pub struct Face3 {
    /// Counter-clockwise seen from outside.
    pub pts: Vec<DVec3>,
    pub part: Part,
    pub smooth: bool,
}

pub struct RoofIn<'a> {
    /// The footprint: outer ring counter-clockwise, courtyards clockwise (cleaned).
    pub rings: &'a [Vec<DVec2>],
    pub eaves: f64,
    pub height: f64,
    pub shape: Shape,
    /// The way the roof slopes down (skillion), or across its ridge (others).
    pub direction: Option<DVec2>,
    /// The ridge across the long side, not along it (`roof:orientation=across`).
    pub across: bool,
    /// A flat roof's parapet height (0: none).
    pub parapet: f64,
}

pub struct RoofOut {
    pub faces: Vec<Face3>,
    /// The walls' top where no roof corner stands on them.
    pub rim: f64,
    /// The shape made (after any fallback).
    pub shape: Shape,
}

pub fn build(r: &RoofIn) -> RoofOut {
    let outer = &r.rings[0];
    let convex = r.rings.len() == 1 && poly::is_convex(outer);
    let shape = if r.height < 0.2 { Shape::Flat } else { r.shape };
    let made = match shape {
        Shape::Flat => return flat(r),
        Shape::Gabled | Shape::Saltbox | Shape::Gambrel | Shape::Round | Shape::Skillion => profile(r, shape),
        Shape::HalfHipped if convex => envelope(r, shape),
        Shape::HalfHipped => profile(r, Shape::Gabled),
        Shape::Hipped | Shape::Mansard if convex => envelope(r, shape),
        Shape::Pyramidal if convex => envelope(r, shape),
        Shape::Pyramidal if r.rings.len() == 1 && star(outer) => apex(r),
        Shape::Dome | Shape::Onion if r.rings.len() == 1 && star(outer) => dome(r, shape),
        _ => hipped(r),
    };
    made.or_else(|| hipped(r)).or_else(|| profile(r, Shape::Gabled)).unwrap_or_else(|| flat(r))
}

fn lift(p: DVec2, z: f64) -> DVec3 {
    DVec3::new(p.x, p.y, z)
}

/// Whether every edge of the ring sees its area's centre (rings drawn in towards it stay inside).
fn star(r: &[DVec2]) -> bool {
    let c = poly::centroid(r);
    (0..r.len()).all(|i| (r[(i + 1) % r.len()] - r[i]).perp_dot(c - r[i]) > 1e-6)
}

/// The axis a profile runs across: the given direction, else across the long side (along it
/// with `across`).
fn profile_axis(r: &RoofIn) -> DVec2 {
    if let Some(d) = r.direction.filter(|d| d.length_squared() > 1e-12) {
        return d.normalize();
    }
    let o = poly::obb(&r.rings[0]);
    if r.across {
        o.long
    } else {
        o.across()
    }
}

/// The profile of a shape: (where across, 0..1; height, 0..1).
fn profile_of(shape: Shape) -> Vec<(f64, f64)> {
    match shape {
        Shape::Skillion => vec![(0.0, 1.0), (1.0, 0.0)],
        Shape::Saltbox => vec![(0.0, 0.0), (0.4, 1.0), (1.0, 0.0)],
        Shape::Gambrel => vec![(0.0, 0.0), (0.18, 0.65), (0.5, 1.0), (0.82, 0.65), (1.0, 0.0)],
        Shape::Round => {
            let n = 8;
            (0..=n).map(|k| {
                let a = std::f64::consts::PI * k as f64 / n as f64;
                ((1.0 - a.cos()) * 0.5, a.sin())
            }).collect()
        }
        _ => vec![(0.0, 0.0), (0.5, 1.0), (1.0, 0.0)],
    }
}

fn profile(r: &RoofIn, shape: Shape) -> Option<RoofOut> {
    let a = profile_axis(r);
    let (lo, hi) = r.rings[0].iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.dot(a)), h.max(p.dot(a))));
    if hi - lo < 1e-6 {
        return None;
    }
    let prof = profile_of(shape);
    let cuts: Vec<f64> = prof[1..prof.len() - 1].iter().map(|(f, _)| lo + f * (hi - lo)).collect();
    let height_at = |d: f64| {
        let f = ((d - lo) / (hi - lo)).clamp(0.0, 1.0);
        let k = prof.windows(2).position(|w| f <= w[1].0).unwrap_or(prof.len() - 2);
        let (p0, p1) = (prof[k], prof[k + 1]);
        let t = if p1.0 > p0.0 { (f - p0.0) / (p1.0 - p0.0) } else { 0.0 };
        r.eaves + r.height * (p0.1 + (p1.1 - p0.1) * t)
    };
    let rings = poly::insert_cuts(r.rings, a, &cuts);
    let t = poly::triangulate(&rings, a, &cuts)?;
    let strip = |i: usize| {
        let c = (t.points[t.tris[i][0]] + t.points[t.tris[i][1]] + t.points[t.tris[i][2]]) / 3.0;
        cuts.iter().filter(|&&k| c.dot(a) > k).count()
    };
    let faces = poly::merge_triangles(&t.tris, strip)
        .into_iter()
        .map(|(_, ring)| Face3 { pts: ring.iter().map(|&i| lift(t.points[i], height_at(t.points[i].dot(a)))).collect(), part: Part::Roof, smooth: false })
        .collect();
    Some(RoofOut { faces, rim: r.eaves, shape })
}

/// z = g · p + c.
#[derive(Clone, Copy, Debug)]
struct Plane {
    g: DVec2,
    c: f64,
}

impl Plane {
    fn at(&self, p: DVec2) -> f64 {
        self.g.dot(p) + self.c
    }
}

/// For each plane, the part of the convex ring where it is the lowest.
fn regions(ring: &[DVec2], planes: &[Plane]) -> Vec<(usize, Vec<DVec2>)> {
    let mut out = Vec::new();
    for i in 0..planes.len() {
        let mut reg = ring.to_vec();
        for j in 0..planes.len() {
            if i == j || reg.len() < 3 {
                continue;
            }
            let n = planes[i].g - planes[j].g;
            if n.length_squared() < 1e-18 {
                // (the same plane twice: the first one keeps it)
                if planes[i].c > planes[j].c + 1e-12 || ((planes[i].c - planes[j].c).abs() <= 1e-12 && j < i) {
                    reg.clear();
                }
                continue;
            }
            reg = poly::clip_half(&reg, n, planes[j].c - planes[i].c);
        }
        if reg.len() >= 3 && poly::area(&reg) > 1e-6 {
            out.push((i, reg));
        }
    }
    out
}

/// Each edge's inward plane rising one metre a metre in (a hipped roof of slope 1).
fn hip_planes(ring: &[DVec2]) -> Vec<Plane> {
    (0..ring.len())
        .map(|k| {
            let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
            let n = (b - a).normalize().perp();
            Plane { g: n, c: -n.dot(a) }
        })
        .collect()
}

fn envelope(r: &RoofIn, shape: Shape) -> Option<RoofOut> {
    let ring = &r.rings[0];
    let hips = hip_planes(ring);
    // the depth of the footprint: how far in its innermost point is
    let tmax = regions(ring, &hips).iter().flat_map(|(i, reg)| reg.iter().map(|p| hips[*i].at(*p))).fold(0.0, f64::max);
    if tmax < 1e-6 {
        return None;
    }
    let scaled = |p: &Plane, k: f64, add: f64| Plane { g: p.g * k, c: p.c * k + add };
    let planes: Vec<Plane> = match shape {
        Shape::Hipped => hips.iter().map(|p| scaled(p, 1.0 / tmax, 0.0)).collect(),
        Shape::Mansard => {
            // steep to 70 % of the height within a quarter of the depth, gentle above
            let dm = (tmax * 0.3).min(1.6);
            let mut v: Vec<Plane> = hips.iter().map(|p| scaled(p, 0.7 / dm, 0.0)).collect();
            v.extend(hips.iter().map(|p| scaled(p, 0.3 / (tmax - dm), 0.7 - 0.3 * dm / (tmax - dm))));
            v
        }
        Shape::Pyramidal => {
            let c = poly::centroid(ring);
            (0..ring.len())
                .filter_map(|k| {
                    let (a, b) = (ring[k], ring[(k + 1) % ring.len()]);
                    let n = (b - a).normalize().perp();
                    let h = (c - a).dot(n);
                    (h > 1e-6).then(|| Plane { g: n / h, c: -(n / h).dot(a) })
                })
                .collect()
        }
        Shape::HalfHipped => {
            let o = poly::obb(ring);
            let (l, x) = (o.long, o.across());
            let (ol, ox) = (o.centre.dot(l), o.centre.dot(x));
            let ha = o.half_short.max(1e-3);
            // the gable walls rise to 60 % of the height, the small hips above them
            let h1 = 0.6;
            let delta = (ha * 0.6).min(o.half_long * 0.4).max(0.1);
            let k = (1.0 - h1) / delta;
            vec![
                Plane { g: -x / ha, c: 1.0 + ox / ha },
                Plane { g: x / ha, c: 1.0 - ox / ha },
                Plane { g: -l * k, c: h1 + k * (o.half_long + ol) },
                Plane { g: l * k, c: h1 + k * (o.half_long - ol) },
            ]
        }
        _ => return None,
    };
    let regs = regions(ring, &planes);
    if regs.is_empty() {
        return None;
    }
    let total: f64 = regs.iter().map(|(_, g)| poly::area(g)).sum();
    if (total - poly::area(ring)).abs() > poly::area(ring) * 1e-6 + 1e-6 {
        return None;
    }
    let faces = regs.into_iter().map(|(i, reg)| Face3 { pts: reg.iter().map(|p| lift(*p, r.eaves + r.height * planes[i].at(*p).max(0.0))).collect(), part: Part::Roof, smooth: false }).collect();
    Some(RoofOut { faces, rim: r.eaves, shape })
}

/// A pyramid with its top over the middle of a star-shaped (not convex) footprint.
fn apex(r: &RoofIn) -> Option<RoofOut> {
    let ring = &r.rings[0];
    let c = lift(poly::centroid(ring), r.eaves + r.height);
    let faces = (0..ring.len()).map(|k| Face3 { pts: vec![lift(ring[k], r.eaves), lift(ring[(k + 1) % ring.len()], r.eaves), c], part: Part::Roof, smooth: false }).collect();
    Some(RoofOut { faces, rim: r.eaves, shape: Shape::Pyramidal })
}

fn hipped(r: &RoofIn) -> Option<RoofOut> {
    let sk = super::skeleton::skeleton(r.rings)?;
    let tmax = sk.nodes.iter().map(|n| n.1).fold(0.0, f64::max);
    if tmax < 1e-6 {
        return None;
    }
    let k = r.height / tmax;
    let mut faces = Vec::new();
    for f in &sk.faces {
        let mut pts: Vec<DVec3> = Vec::with_capacity(f.len());
        for &n in f {
            let (p, t) = sk.nodes[n];
            let q = lift(p, r.eaves + t * k);
            if pts.last().is_none_or(|l: &DVec3| l.distance(q) > 1e-7) {
                pts.push(q);
            }
        }
        while pts.len() > 1 && pts[0].distance(*pts.last().unwrap()) <= 1e-7 {
            pts.pop();
        }
        if pts.len() >= 3 {
            faces.push(Face3 { pts, part: Part::Roof, smooth: false });
        }
    }
    Some(RoofOut { faces, rim: r.eaves, shape: Shape::Hipped })
}

/// A dome (a quarter circle drawn round) or an onion over a star-shaped footprint.
fn dome(r: &RoofIn, shape: Shape) -> Option<RoofOut> {
    let ring = &r.rings[0];
    let c = poly::centroid(ring);
    // (how far out, how high) of each ring, the last the top
    let prof: Vec<(f64, f64)> = match shape {
        Shape::Onion => vec![(1.0, 0.0), (1.12, 0.12), (1.2, 0.26), (1.1, 0.42), (0.82, 0.56), (0.5, 0.68), (0.25, 0.8), (0.1, 0.92), (0.0, 1.0)],
        _ => {
            let n = 7;
            (0..=n).map(|k| {
                let a = std::f64::consts::FRAC_PI_2 * k as f64 / n as f64;
                (a.cos(), a.sin())
            }).collect()
        }
    };
    let at = |i: usize, (s, h): (f64, f64)| lift(c + (ring[i] - c) * s, r.eaves + r.height * h);
    let n = ring.len();
    let mut faces = Vec::new();
    for w in prof.windows(2) {
        for i in 0..n {
            let j = (i + 1) % n;
            let pts = if w[1].0 < 1e-9 { vec![at(i, w[0]), at(j, w[0]), lift(c, r.eaves + r.height * w[1].1)] } else { vec![at(i, w[0]), at(j, w[0]), at(j, w[1]), at(i, w[1])] };
            faces.push(Face3 { pts, part: Part::Roof, smooth: true });
        }
    }
    Some(RoofOut { faces, rim: r.eaves, shape })
}

/// Each ring moved in by `d` (corners mitred); None where that does not leave clean rings.
pub fn inset(rings: &[Vec<DVec2>], d: f64) -> Option<Vec<Vec<DVec2>>> {
    let mut out = Vec::with_capacity(rings.len());
    for r in rings {
        let n = r.len();
        let mut q = Vec::with_capacity(n);
        for i in 0..n {
            let (a, b, c) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
            let (na, nb) = ((b - a).normalize().perp(), (c - b).normalize().perp());
            let den = 1.0 + na.dot(nb);
            if den < 0.1 {
                return None;
            }
            q.push(b + (na + nb) / den * d);
        }
        // (no edge turned round, nothing crossed)
        for i in 0..n {
            if (r[(i + 1) % n] - r[i]).dot(q[(i + 1) % n] - q[i]) <= 0.0 {
                return None;
            }
        }
        if poly::area(&q).signum() != poly::area(r).signum() {
            return None;
        }
        out.push(q);
    }
    poly::simple(&out).then_some(out)
}

/// A flat top inside a parapet `r.parapet` high (a quarter of a metre thick where the
/// footprint allows, else a thin one).
fn flat(r: &RoofIn) -> RoofOut {
    let top = r.eaves + r.parapet;
    let mut faces = Vec::new();
    let cap_rings = if r.parapet > 0.0 {
        let inner = inset(r.rings, 0.25).unwrap_or_else(|| r.rings.to_vec());
        for (o, i) in r.rings.iter().zip(&inner) {
            let n = o.len();
            for k in 0..n {
                let j = (k + 1) % n;
                if o[k].distance(i[k]) > 1e-6 || o[j].distance(i[j]) > 1e-6 {
                    faces.push(Face3 { pts: vec![lift(o[k], top), lift(o[j], top), lift(i[j], top), lift(i[k], top)], part: Part::Concrete, smooth: false });
                }
                faces.push(Face3 { pts: vec![lift(i[k], top), lift(i[j], top), lift(i[j], r.eaves), lift(i[k], r.eaves)], part: Part::Concrete, smooth: false });
            }
        }
        inner
    } else {
        r.rings.to_vec()
    };
    match poly::triangulate(&cap_rings, DVec2::X, &[]) {
        Some(t) => {
            for (_, ring) in poly::merge_triangles(&t.tris, |_| 0) {
                faces.push(Face3 { pts: ring.iter().map(|&i| lift(t.points[i], r.eaves)).collect(), part: Part::Roof, smooth: false });
            }
        }
        None => faces.push(Face3 { pts: cap_rings[0].iter().map(|p| lift(*p, r.eaves)).collect(), part: Part::Roof, smooth: false }),
    }
    RoofOut { faces, rim: top, shape: Shape::Flat }
}
