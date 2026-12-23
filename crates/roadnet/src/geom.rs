//! Plane geometry shared by every stage.
//!
//! Conventions (the same as openMapper's and OMSI's):
//! * world metres, x east, y north;
//! * a heading is degrees clockwise from north: `dir(0) = (0, 1)`, `dir(90) = (1, 0)`;
//! * "right" of a heading is 90° clockwise of it;
//! * a [`Seg`] is a straight (radius 0) or a circular arc; a positive radius turns right.

use glam::DVec2;
use serde::{Deserialize, Serialize};

pub type V2 = DVec2;

/// The unit vector a heading points along.
pub fn dir(h: f64) -> V2 {
    let r = h.to_radians();
    V2::new(r.sin(), r.cos())
}

/// The unit vector right of a heading.
pub fn right(h: f64) -> V2 {
    let d = dir(h);
    V2::new(d.y, -d.x)
}

/// The heading a vector points along.
pub fn heading_of(v: V2) -> f64 {
    norm_deg(v.x.atan2(v.y).to_degrees())
}

/// `h` in 0..360.
pub fn norm_deg(h: f64) -> f64 {
    let r = h.rem_euclid(360.0);
    if r >= 360.0 { 0.0 } else { r }
}

/// `h` in -180..180.
pub fn wrap180(h: f64) -> f64 {
    let r = norm_deg(h);
    if r > 180.0 { r - 360.0 } else { r }
}

/// The turn from heading `a` to heading `b` (degrees, + right / clockwise), in -180..180.
pub fn turn(a: f64, b: f64) -> f64 {
    wrap180(b - a)
}

/// A pose on the plane: a point and the heading there.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub at: V2,
    pub heading: f64,
}

impl Frame {
    pub fn new(at: V2, heading: f64) -> Frame {
        Frame { at, heading: norm_deg(heading) }
    }

    pub fn dir(&self) -> V2 {
        dir(self.heading)
    }

    pub fn right(&self) -> V2 {
        right(self.heading)
    }

    /// The same point facing the other way.
    pub fn reversed(&self) -> Frame {
        Frame::new(self.at, self.heading + 180.0)
    }

    /// A point `along` ahead and `across` to the right.
    pub fn local(&self, along: f64, across: f64) -> V2 {
        self.at + self.dir() * along + self.right() * across
    }
}

/// A straight or a circular arc: the piece an OMSI spline is made of.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seg {
    pub start: V2,
    /// Heading at the start.
    pub heading: f64,
    pub length: f64,
    /// 0 straight; > 0 turns right with this radius; < 0 turns left.
    pub radius: f64,
}

impl Seg {
    pub fn straight(start: V2, heading: f64, length: f64) -> Seg {
        Seg { start, heading: norm_deg(heading), length, radius: 0.0 }
    }

    /// Curvature (1/m, + right).
    pub fn curvature(&self) -> f64 {
        if self.radius == 0.0 { 0.0 } else { 1.0 / self.radius }
    }

    /// Degrees turned over the whole piece (+ right).
    pub fn sweep(&self) -> f64 {
        (self.length * self.curvature()).to_degrees()
    }

    pub fn heading_at(&self, s: f64) -> f64 {
        norm_deg(self.heading + (s * self.curvature()).to_degrees())
    }

    pub fn point(&self, s: f64) -> V2 {
        if self.radius == 0.0 {
            return self.start + dir(self.heading) * s;
        }
        // the centre lies right of the start for a right turn, left for a left one
        let r = self.radius;
        let c = self.start + right(self.heading) * r;
        let h = self.heading_at(s);
        c - right(h) * r
    }

    pub fn end(&self) -> V2 {
        self.point(self.length)
    }

    pub fn end_heading(&self) -> f64 {
        self.heading_at(self.length)
    }

    pub fn start_frame(&self) -> Frame {
        Frame::new(self.start, self.heading)
    }

    pub fn end_frame(&self) -> Frame {
        Frame::new(self.end(), self.end_heading())
    }

    /// The same piece run the other way.
    pub fn reversed(&self) -> Seg {
        Seg { start: self.end(), heading: norm_deg(self.end_heading() + 180.0), length: self.length, radius: -self.radius }
    }

    /// Points along it at most `step` apart, both ends included.
    pub fn sample(&self, step: f64) -> Vec<V2> {
        let n = ((self.length / step.max(0.01)).ceil() as usize).max(1);
        (0..=n).map(|k| self.point(self.length * k as f64 / n as f64)).collect()
    }
}

/// A chain of pieces (a street's axis).
pub fn chain_length(segs: &[Seg]) -> f64 {
    segs.iter().map(|s| s.length).sum()
}

/// The point and heading `s` metres along a chain (clamped to it).
pub fn chain_at(segs: &[Seg], s: f64) -> Frame {
    let mut left = s.max(0.0);
    for g in segs {
        if left <= g.length {
            return Frame::new(g.point(left), g.heading_at(left));
        }
        left -= g.length;
    }
    match segs.last() {
        Some(g) => g.end_frame(),
        None => Frame::new(V2::ZERO, 0.0),
    }
}

/// A chain sampled as a polyline, at most `step` apart.
pub fn chain_points(segs: &[Seg], step: f64) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::new();
    for g in segs {
        let pts = g.sample(step);
        let skip = usize::from(!out.is_empty());
        out.extend(pts.into_iter().skip(skip));
    }
    out
}

/// The largest gap (m) and heading break (degrees) between consecutive pieces.
pub fn chain_joints(segs: &[Seg]) -> (f64, f64) {
    let mut gap: f64 = 0.0;
    let mut brk: f64 = 0.0;
    for w in segs.windows(2) {
        gap = gap.max((w[0].end() - w[1].start).length());
        brk = brk.max(turn(w[0].end_heading(), w[1].heading).abs());
    }
    (gap, brk)
}

/// The length of a polyline.
pub fn length(p: &[V2]) -> f64 {
    p.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// The point and unit direction `s` metres along a polyline (clamped).
pub fn point_at(p: &[V2], s: f64) -> (V2, V2) {
    if p.len() < 2 {
        return (p.first().copied().unwrap_or(V2::ZERO), V2::Y);
    }
    let mut left = s.max(0.0);
    for w in p.windows(2) {
        let l = (w[1] - w[0]).length();
        if l <= 1e-9 {
            continue;
        }
        if left <= l {
            let d = (w[1] - w[0]) / l;
            return (w[0] + d * left, d);
        }
        left -= l;
    }
    let n = p.len();
    let d = (p[n - 1] - p[n - 2]).normalize_or(V2::Y);
    (p[n - 1], d)
}

/// The heading of a polyline leaving its start (`at_end` false) or its end (pointing out of
/// the line, away from its body), averaged over the first `over` metres.
pub fn end_heading(p: &[V2], at_end: bool, over: f64) -> f64 {
    let total = length(p);
    if at_end {
        let (q, _) = point_at(p, (total - over).max(0.0));
        heading_of(p[p.len() - 1] - q)
    } else {
        let (q, _) = point_at(p, over.min(total));
        heading_of(p[0] - q)
    }
}

/// The part of a polyline between `from` and `to` metres along it.
pub fn sub(p: &[V2], from: f64, to: f64) -> Vec<V2> {
    let (from, to) = (from.max(0.0), to.min(length(p)));
    if to <= from || p.len() < 2 {
        return Vec::new();
    }
    let mut out = vec![point_at(p, from).0];
    let mut s = 0.0;
    for w in p.windows(2) {
        let l = (w[1] - w[0]).length();
        let s1 = s + l;
        if s1 > from + 1e-9 && s1 < to - 1e-9 {
            out.push(w[1]);
        }
        s = s1;
    }
    out.push(point_at(p, to).0);
    out
}

/// From `p` to the segment a–b.
pub fn dist_to_segment(p: V2, a: V2, b: V2) -> f64 {
    (p - closest_on_segment(p, a, b)).length()
}

pub fn closest_on_segment(p: V2, a: V2, b: V2) -> V2 {
    let ab = b - a;
    let l2 = ab.length_squared();
    if l2 < 1e-12 {
        return a;
    }
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    a + ab * t
}

/// Where `p` lies by a polyline: (metres along it, signed distance, + right of it).
pub fn project(line: &[V2], p: V2) -> (f64, f64) {
    let mut best = (0.0, f64::INFINITY, 0.0);
    let mut s = 0.0;
    for w in line.windows(2) {
        let ab = w[1] - w[0];
        let l = ab.length();
        if l < 1e-9 {
            continue;
        }
        let t = ((p - w[0]).dot(ab) / (l * l)).clamp(0.0, 1.0);
        let q = w[0] + ab * t;
        let d = (p - q).length();
        if d < best.1 {
            let side = if ab.perp_dot(p - w[0]) > 0.0 { -1.0 } else { 1.0 };
            best = (s + t * l, d, side);
        }
        s += l;
    }
    (best.0, best.1 * best.2)
}

/// The shortest distance from `p` to a polyline.
pub fn dist_to_line(line: &[V2], p: V2) -> f64 {
    line.windows(2).map(|w| dist_to_segment(p, w[0], w[1])).fold(f64::INFINITY, f64::min)
}

/// Where the segments a–b and c–d cross: (t on a–b, u on c–d), both in 0..1.
pub fn seg_cross(a: V2, b: V2, c: V2, d: V2) -> Option<(f64, f64)> {
    let r = b - a;
    let s = d - c;
    let den = r.perp_dot(s);
    if den.abs() < 1e-12 {
        return None;
    }
    let t = (c - a).perp_dot(s) / den;
    let u = (c - a).perp_dot(r) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some((t, u))
}

/// Where the lines p + a·d and q + b·e cross: (a, b).
pub fn line_cross(p: V2, d: V2, q: V2, e: V2) -> Option<(f64, f64)> {
    let det = d.perp_dot(e);
    if det.abs() < 1e-9 {
        return None;
    }
    let v = q - p;
    Some((v.perp_dot(e) / det, v.perp_dot(d) / det))
}

/// A polyline moved `d` to its right (left when negative), its corners mitred (a mitre
/// longer than 3·|d| is cut short).
pub fn offset(p: &[V2], d: f64) -> Vec<V2> {
    let n = p.len();
    if n < 2 {
        return p.to_vec();
    }
    let normal = |a: V2, b: V2| {
        let t = (b - a).normalize_or(V2::Y);
        V2::new(t.y, -t.x)
    };
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let m = if i == 0 {
            normal(p[0], p[1])
        } else if i == n - 1 {
            normal(p[n - 2], p[n - 1])
        } else {
            let (n0, n1) = (normal(p[i - 1], p[i]), normal(p[i], p[i + 1]));
            let m = (n0 + n1).normalize_or(n0);
            let c = m.dot(n0).max(1.0 / 3.0);
            m / c
        };
        out.push(p[i] + m * d);
    }
    out
}

/// Twice the signed area of a ring (+ counter-clockwise).
pub fn area2(ring: &[V2]) -> f64 {
    let n = ring.len();
    (0..n).map(|i| ring[i].perp_dot(ring[(i + 1) % n])).sum()
}

/// Is `p` inside the ring (even-odd)?
pub fn inside(ring: &[V2], p: V2) -> bool {
    let n = ring.len();
    let mut c = false;
    let mut j = n.wrapping_sub(1);
    for i in 0..n {
        let (a, b) = (ring[i], ring[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
        j = i;
    }
    c
}

/// The outline of a band along a polyline: `left` to its left, `right` to its right (both
/// positive), as one ring.
pub fn band(line: &[V2], left: f64, right: f64) -> Vec<V2> {
    let mut l = offset(line, -left);
    let r = offset(line, right);
    l.extend(r.into_iter().rev());
    l
}

/// Axis-aligned box.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bbox {
    pub min: V2,
    pub max: V2,
}

impl Default for Bbox {
    fn default() -> Bbox {
        Bbox::EMPTY
    }
}

impl Bbox {
    pub const EMPTY: Bbox = Bbox { min: V2::splat(f64::INFINITY), max: V2::splat(f64::NEG_INFINITY) };

    pub fn of(p: &[V2]) -> Bbox {
        p.iter().fold(Bbox::EMPTY, |b, q| Bbox { min: b.min.min(*q), max: b.max.max(*q) })
    }

    pub fn grow(&self, d: f64) -> Bbox {
        Bbox { min: self.min - V2::splat(d), max: self.max + V2::splat(d) }
    }

    pub fn overlaps(&self, o: &Bbox) -> bool {
        self.min.x <= o.max.x && o.min.x <= self.max.x && self.min.y <= o.max.y && o.min.y <= self.max.y
    }

    pub fn contains(&self, p: V2) -> bool {
        p.cmpge(self.min).all() && p.cmple(self.max).all()
    }

    pub fn union(&self, o: &Bbox) -> Bbox {
        Bbox { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
}

/// A uniform grid of items' boxes, for "what is near here" over many items.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    cell: f64,
    cells: std::collections::HashMap<(i32, i32), Vec<usize>>,
}

impl Grid {
    pub fn new(cell: f64) -> Grid {
        Grid { cell: cell.max(0.5), cells: Default::default() }
    }

    fn key(&self, p: V2) -> (i32, i32) {
        ((p.x / self.cell).floor() as i32, (p.y / self.cell).floor() as i32)
    }

    pub fn insert(&mut self, item: usize, b: Bbox) {
        let (a, c) = (self.key(b.min), self.key(b.max));
        for x in a.0..=c.0 {
            for y in a.1..=c.1 {
                self.cells.entry((x, y)).or_default().push(item);
            }
        }
    }

    /// The items whose boxes may touch `b` (each once, ascending).
    pub fn query(&self, b: Bbox) -> Vec<usize> {
        let (a, c) = (self.key(b.min), self.key(b.max));
        let mut out = Vec::new();
        for x in a.0..=c.0 {
            for y in a.1..=c.1 {
                if let Some(v) = self.cells.get(&(x, y)) {
                    out.extend_from_slice(v);
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// A deterministic number in 0..1 from a few integers (choices that must not depend on
/// the order things are made in).
pub fn hash01(a: i64, b: i64, c: u64) -> f64 {
    let mut x = (a as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (b as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ c.wrapping_mul(0x1656_67B1_9E37_79F9);
    x ^= x >> 33;
    x = x.wrapping_mul(0xFF51_AFD7_ED55_8CCD);
    x ^= x >> 33;
    x = x.wrapping_mul(0xC4CE_B9FE_1A85_EC53);
    x ^= x >> 33;
    (x >> 11) as f64 / (1u64 << 53) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headings_follow_omsi() {
        assert!((dir(0.0) - V2::Y).length() < 1e-12);
        assert!((dir(90.0) - V2::X).length() < 1e-12);
        assert!((right(0.0) - V2::X).length() < 1e-12);
        assert!((heading_of(V2::new(-1.0, 0.0)) - 270.0).abs() < 1e-9);
        assert!((turn(350.0, 10.0) - 20.0).abs() < 1e-9);
    }

    #[test]
    fn a_right_arc_turns_right_and_reverses() {
        let g = Seg { start: V2::ZERO, heading: 0.0, length: std::f64::consts::FRAC_PI_2 * 10.0, radius: 10.0 };
        assert!((g.end() - V2::new(10.0, 10.0)).length() < 1e-9);
        assert!((g.end_heading() - 90.0).abs() < 1e-9);
        let r = g.reversed();
        assert!((r.end() - V2::ZERO).length() < 1e-9);
        assert!((r.end_heading() - 180.0).abs() < 1e-9);
    }

    #[test]
    fn projection_and_offset() {
        let l = [V2::ZERO, V2::new(0.0, 10.0)];
        let (s, d) = project(&l, V2::new(2.0, 4.0));
        assert!((s - 4.0).abs() < 1e-9 && (d - 2.0).abs() < 1e-9, "{s} {d}");
        let o = offset(&l, 3.0);
        assert!((o[0] - V2::new(3.0, 0.0)).length() < 1e-9);
    }
}
