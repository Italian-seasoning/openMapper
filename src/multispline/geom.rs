//! Parallel curves of OMSI's spline pieces, and a chain of pieces read as one way to measure
//! along and beside.

use glam::DVec2;
use omsi_geometry::SplineCurve;

use crate::roads::{self, Seg};

/// The tightest arc a parallel may be bent to (m): tighter, and the spline's own width folds
/// over itself on its inner side.
pub const MIN_RADIUS: f64 = 1.0;

/// The longest piece laid where a way is carried on past its end in a straight line (m), as
/// a road is cut.
const PIECE: f64 = 50.0;

/// `s` moved `off` metres to its right (negative: left), as OMSI lays it exactly: a straight
/// beside it, an arc round the same centre with its radius the offset less on the side it
/// turns to and more on the other. None where the inner side would come to the centre.
pub fn offset(s: &Seg, off: f64) -> Option<Seg> {
    let start = s.start + roads::right(s.heading) * off;
    if s.radius == 0.0 {
        return Some(Seg { start, ..*s });
    }
    // (a positive radius turns right: the centre lies on the right, and going right comes
    // closer to it)
    let r = s.radius - off;
    if r.signum() != s.radius.signum() || r.abs() < MIN_RADIUS {
        return None;
    }
    Some(Seg { start, heading: s.heading, length: s.length * r / s.radius, radius: r })
}

/// Every piece moved alike; None if one cannot be.
pub fn offset_all(segs: &[Seg], off: f64) -> Option<Vec<Seg>> {
    segs.iter().map(|s| offset(s, off)).collect()
}

/// The pieces run the other way: the last first, each turned round.
pub fn reverse_all(segs: &[Seg]) -> Vec<Seg> {
    segs.iter().rev().map(roads::reverse).collect()
}

/// Where `p` lies by a piece: how far along it its nearest point is (clamped to the piece)
/// and that point.
fn nearest_on(s: &Seg, p: DVec2) -> (f64, DVec2) {
    if s.radius == 0.0 {
        let along = (p - s.start).dot(roads::dir(s.heading)).clamp(0.0, s.length);
        return (along, s.point(along));
    }
    let centre = s.start + roads::right(s.heading) * s.radius;
    let (u, v) = (s.start - centre, p - centre);
    // (the angle from the start round to `p`, the way the arc turns: a right turn is clockwise)
    let ccw = (u.x * v.y - u.y * v.x).atan2(u.dot(v));
    let r = s.radius.abs();
    let mut a = if s.radius > 0.0 { -ccw } else { ccw };
    // (an arc of more than a half turn: the angle behind the start may be the far part of it)
    let full = std::f64::consts::TAU;
    if a < 0.0 && (a + full) * r - s.length < -a * r {
        a += full;
    }
    let along = (a * r).clamp(0.0, s.length);
    (along, s.point(along))
}

/// A place on a way, as a spline of it has it there.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Station {
    pub pos: DVec2,
    pub heading: f64,
    pub z: f64,
    /// Rise per metre along the way.
    pub slope: f64,
    /// Banking (OMSI's percent: a point `x` m to the right lies `x * cant / 100` lower).
    pub cant: f64,
}

/// A chain of splines read as one way, each piece turned the way it runs.
#[derive(Debug, Clone)]
pub struct Way {
    parts: Vec<(SplineCurve, f64)>,
}

impl Way {
    /// From its curves in their order, each already run the way the chain goes.
    pub fn new(curves: Vec<SplineCurve>) -> Option<Way> {
        if curves.is_empty() {
            return None;
        }
        let mut from = 0.0;
        let parts = curves
            .into_iter()
            .map(|c| {
                let at = from;
                from += c.length;
                (c, at)
            })
            .collect();
        Some(Way { parts })
    }

    pub fn length(&self) -> f64 {
        self.parts.last().map(|(c, f)| f + c.length).unwrap_or(0.0)
    }

    fn seg(c: &SplineCurve) -> Seg {
        Seg { start: c.start.truncate(), heading: c.heading_deg, length: c.length, radius: c.radius }
    }

    /// The nearest place on the way to `p`, the straight lines on past its two ends included:
    /// how far along it (negative: before its start), and how far to its right `p` lies.
    pub fn project(&self, p: DVec2) -> (f64, f64) {
        let mut best = (f64::MAX, 0.0, 0.0);
        let mut take = |d: f64, s: f64, lat: f64| {
            if d < best.0 {
                best = (d, s, lat);
            }
        };
        for (c, from) in &self.parts {
            let seg = Self::seg(c);
            let (along, q) = nearest_on(&seg, p);
            take((p - q).length(), from + along, (p - q).dot(roads::right(seg.heading_at(along))));
        }
        let (first, total) = (self.at(0.0), self.length());
        let t = (p - first.pos).dot(roads::dir(first.heading));
        if t < 0.0 {
            let q = first.pos + roads::dir(first.heading) * t;
            take((p - q).length(), t, (p - q).dot(roads::right(first.heading)));
        }
        let last = self.at(total);
        let t = (p - last.pos).dot(roads::dir(last.heading));
        if t > 0.0 {
            let q = last.pos + roads::dir(last.heading) * t;
            take((p - q).length(), total + t, (p - q).dot(roads::right(last.heading)));
        }
        (best.1, best.2)
    }

    /// The way at `s` along it; before its start and past its end it goes on straight, as
    /// steep and as banked as it is there.
    pub fn at(&self, s: f64) -> Station {
        let total = self.length();
        let (c, local, beyond) = if s < 0.0 {
            (&self.parts[0].0, 0.0, s)
        } else if s > total {
            let (c, _) = self.parts.last().unwrap();
            (c, c.length, s - total)
        } else {
            let (c, from) = self.parts.iter().find(|(c, f)| s <= f + c.length).unwrap_or(self.parts.last().unwrap());
            (c, (s - from).clamp(0.0, c.length), 0.0)
        };
        let p = c.point_at(local);
        let heading = roads::norm_deg(c.heading_at(local));
        let slope = c.slope_at(local);
        Station { pos: p.truncate() + roads::dir(heading) * beyond, heading, z: p.z + slope * beyond, slope, cant: c.cant_at(local) }
    }

    /// The way from `a` to `b` along it (`a` < `b`), cut where its splines meet (and every
    /// 50 m on a straight carried on past an end): each piece with the way at its two ends.
    pub fn stretch(&self, a: f64, b: f64) -> Vec<(Seg, Station, Station)> {
        let total = self.length();
        let mut cuts = vec![a];
        let mut x = a;
        // (before the start: pieces of up to 50 m, the last one ending at the start)
        while x < 0.0_f64.min(b) {
            x = (x + PIECE).min(0.0).min(b);
            cuts.push(x);
        }
        for (c, from) in &self.parts {
            let end = from + c.length;
            if end > x + 1e-6 && end < b - 1e-6 {
                x = end;
                cuts.push(x);
            }
        }
        while x < b - 1e-6 {
            x = if x < total { total.min(b) } else { (x + PIECE).min(b) };
            if x > *cuts.last().unwrap() + 1e-6 {
                cuts.push(x);
            }
        }
        let mut out = Vec::new();
        for w in cuts.windows(2) {
            let (x, y) = (w[0], w[1]);
            if y - x < 0.01 {
                continue;
            }
            let (sa, sb) = (self.at(x), self.at(y));
            let mid = (x + y) * 0.5;
            let seg = match self.parts.iter().find(|(c, f)| mid >= *f && mid <= f + c.length) {
                Some((c, from)) => Self::seg(c).piece(x - from, y - from),
                None => Seg { start: sa.pos, heading: sa.heading, length: y - x, radius: 0.0 },
            };
            out.push((seg, sa, sb));
        }
        out
    }
}
