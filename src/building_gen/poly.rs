//! Plane polygons for the building maker: footprints cleaned, their bounding box, half-plane
//! clipping, and a footprint with its courtyards cut into triangles along given lines (the
//! breaks of a roof's profile) and gathered back into the polygons between them.

use glam::DVec2;
use spade::{ConstrainedDelaunayTriangulation, Point2, Triangulation};

/// Signed area (positive: counter-clockwise).
pub fn area(r: &[DVec2]) -> f64 {
    (0..r.len()).map(|i| r[i].perp_dot(r[(i + 1) % r.len()])).sum::<f64>() * 0.5
}

/// The area's centre of a ring (its corners' mean for a degenerate one).
pub fn centroid(r: &[DVec2]) -> DVec2 {
    let a = area(r);
    if a.abs() < 1e-9 {
        return r.iter().copied().sum::<DVec2>() / r.len().max(1) as f64;
    }
    let mut c = DVec2::ZERO;
    for i in 0..r.len() {
        let (p, q) = (r[i], r[(i + 1) % r.len()]);
        c += (p + q) * p.perp_dot(q);
    }
    c / (6.0 * a)
}

pub fn inside(r: &[DVec2], p: DVec2) -> bool {
    let mut c = false;
    let n = r.len();
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let (a, b) = (r[i], r[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
        j = i;
    }
    c
}

/// Inside the first ring and outside the others.
pub fn inside_shape(rings: &[Vec<DVec2>], p: DVec2) -> bool {
    rings.first().is_some_and(|o| inside(o, p)) && !rings[1..].iter().any(|h| inside(h, p))
}

/// Whether a counter-clockwise ring is convex (straight corners allowed).
pub fn is_convex(r: &[DVec2]) -> bool {
    let n = r.len();
    (0..n).all(|i| {
        let (a, b, c) = (r[(i + n - 1) % n], r[i], r[(i + 1) % n]);
        (b - a).perp_dot(c - b) >= -1e-9 * (b - a).length() * (c - b).length()
    })
}

/// The ring with corners closer than `min_len` merged, straight corners (turning less than
/// `min_turn_deg`) and spikes dropped. None if less than a triangle is left.
pub fn clean(r: &[DVec2], min_len: f64, min_turn_deg: f64) -> Option<Vec<DVec2>> {
    let mut v: Vec<DVec2> = Vec::with_capacity(r.len());
    for &p in r {
        if v.last().is_none_or(|q: &DVec2| q.distance(p) >= min_len) {
            v.push(p);
        }
    }
    while v.len() > 1 && v[0].distance(*v.last().unwrap()) < min_len {
        v.pop();
    }
    let sin_min = min_turn_deg.to_radians().sin();
    loop {
        let n = v.len();
        if n < 3 {
            return None;
        }
        let mut drop = None;
        for i in 0..n {
            let (a, b, c) = (v[(i + n - 1) % n], v[i], v[(i + 1) % n]);
            let (d1, d2) = (b - a, c - b);
            let (l1, l2) = (d1.length(), d2.length());
            if l1 < 1e-9 || l2 < 1e-9 {
                drop = Some(i);
                break;
            }
            let s = d1.perp_dot(d2) / (l1 * l2);
            // (straight on, or doubling back on itself)
            if s.abs() < sin_min {
                drop = Some(i);
                break;
            }
        }
        match drop {
            Some(i) => {
                v.remove(i);
            }
            None => break,
        }
    }
    (area(&v).abs() > 1e-6).then_some(v)
}

fn seg_cross(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
    let o = |p: DVec2, q: DVec2, r: DVec2| (q - p).perp_dot(r - p);
    let (d1, d2, d3, d4) = (o(c, d, a), o(c, d, b), o(a, b, c), o(a, b, d));
    ((d1 > 1e-12 && d2 < -1e-12) || (d1 < -1e-12 && d2 > 1e-12)) && ((d3 > 1e-12 && d4 < -1e-12) || (d3 < -1e-12 && d4 > 1e-12))
}

/// Whether no two edges of the rings cross.
pub fn simple(rings: &[Vec<DVec2>]) -> bool {
    let edges: Vec<(DVec2, DVec2)> = rings.iter().flat_map(|r| (0..r.len()).map(move |i| (r[i], r[(i + 1) % r.len()]))).collect();
    for i in 0..edges.len() {
        for j in i + 1..edges.len() {
            if seg_cross(edges[i].0, edges[i].1, edges[j].0, edges[j].1) {
                return false;
            }
        }
    }
    true
}

/// The convex hull, counter-clockwise.
pub fn hull(pts: &[DVec2]) -> Vec<DVec2> {
    let mut p: Vec<DVec2> = pts.to_vec();
    p.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    p.dedup_by(|a, b| a.distance(*b) < 1e-9);
    if p.len() < 3 {
        return p;
    }
    let mut lower: Vec<DVec2> = Vec::new();
    for &q in &p {
        while lower.len() >= 2 && (lower[lower.len() - 1] - lower[lower.len() - 2]).perp_dot(q - lower[lower.len() - 1]) <= 0.0 {
            lower.pop();
        }
        lower.push(q);
    }
    let mut upper: Vec<DVec2> = Vec::new();
    for &q in p.iter().rev() {
        while upper.len() >= 2 && (upper[upper.len() - 1] - upper[upper.len() - 2]).perp_dot(q - upper[upper.len() - 1]) <= 0.0 {
            upper.pop();
        }
        upper.push(q);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}

/// The smallest rectangle round the points: its centre, the unit direction of its long side,
/// and its half length and half width.
#[derive(Clone, Copy, Debug)]
pub struct Obb {
    pub centre: DVec2,
    pub long: DVec2,
    pub half_long: f64,
    pub half_short: f64,
}

impl Obb {
    pub fn across(&self) -> DVec2 {
        self.long.perp()
    }
}

pub fn obb(pts: &[DVec2]) -> Obb {
    let h = hull(pts);
    let mut best: Option<(f64, Obb)> = None;
    for i in 0..h.len() {
        let d = (h[(i + 1) % h.len()] - h[i]).normalize_or_zero();
        if d == DVec2::ZERO {
            continue;
        }
        let n = d.perp();
        let (mut lo, mut hi) = (DVec2::splat(f64::MAX), DVec2::splat(f64::MIN));
        for p in &h {
            let q = DVec2::new(p.dot(d), p.dot(n));
            lo = lo.min(q);
            hi = hi.max(q);
        }
        let size = hi - lo;
        let a = size.x * size.y;
        // (ties to the earlier edge, and the long side named the long one)
        if best.as_ref().is_none_or(|b| a < b.0 - 1e-9) {
            let mid = (lo + hi) * 0.5;
            let centre = d * mid.x + n * mid.y;
            let o = if size.x >= size.y { Obb { centre, long: d, half_long: size.x * 0.5, half_short: size.y * 0.5 } } else { Obb { centre, long: n, half_long: size.y * 0.5, half_short: size.x * 0.5 } };
            best = Some((a, o));
        }
    }
    best.map(|b| b.1).unwrap_or(Obb { centre: pts.first().copied().unwrap_or_default(), long: DVec2::X, half_long: 0.0, half_short: 0.0 })
}

/// A convex polygon cut to the side where `n · p <= c` (Sutherland–Hodgman).
pub fn clip_half(poly: &[DVec2], n: DVec2, c: f64) -> Vec<DVec2> {
    let mut out = Vec::with_capacity(poly.len() + 1);
    let k = poly.len();
    for i in 0..k {
        let (a, b) = (poly[i], poly[(i + 1) % k]);
        let (da, db) = (n.dot(a) - c, n.dot(b) - c);
        if da <= 0.0 {
            out.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            out.push(a + (b - a) * (da / (da - db)));
        }
    }
    // (corners the cut put on top of each other)
    out.dedup_by(|a, b| a.distance(*b) < 1e-9);
    while out.len() > 1 && out[0].distance(*out.last().unwrap()) < 1e-9 {
        out.pop();
    }
    out
}

/// The rings with a corner put wherever they cross one of the lines `axis · p = cut`.
pub fn insert_cuts(rings: &[Vec<DVec2>], axis: DVec2, cuts: &[f64]) -> Vec<Vec<DVec2>> {
    rings
        .iter()
        .map(|r| {
            let mut out = Vec::with_capacity(r.len() * 2);
            for i in 0..r.len() {
                let (a, b) = (r[i], r[(i + 1) % r.len()]);
                out.push(a);
                let (da, db) = (a.dot(axis), b.dot(axis));
                let mut hits: Vec<(f64, DVec2)> = cuts
                    .iter()
                    .filter(|&&c| (da < c - 1e-9 && db > c + 1e-9) || (da > c + 1e-9 && db < c - 1e-9))
                    .map(|&c| {
                        let t = (c - da) / (db - da);
                        // (exactly on the line, so the faces on both sides find it)
                        let mut p = a + (b - a) * t;
                        p += axis * (c - p.dot(axis));
                        (t, p)
                    })
                    .collect();
                hits.sort_by(|x, y| x.0.total_cmp(&y.0));
                out.extend(hits.into_iter().map(|h| h.1));
            }
            out
        })
        .collect()
}

/// A shape cut into triangles: its points (the rings' corners first, in order) and its
/// triangles (counter-clockwise), with segments along `axis · p = cut` kept as edges.
pub struct Tris {
    pub points: Vec<DVec2>,
    pub tris: Vec<[usize; 3]>,
}

/// Triangulate the shape (first ring outer, counter-clockwise; the others holes) whose rings
/// already have their corners on the cut lines ([`insert_cuts`]).
pub fn triangulate(rings: &[Vec<DVec2>], axis: DVec2, cuts: &[f64]) -> Option<Tris> {
    let points: Vec<DVec2> = rings.iter().flatten().copied().collect();
    let mut cdt: ConstrainedDelaunayTriangulation<Point2<f64>> = ConstrainedDelaunayTriangulation::new();
    let mut owner: Vec<Option<usize>> = Vec::new();
    let mut handle = Vec::with_capacity(points.len());
    for (i, p) in points.iter().enumerate() {
        let h = cdt.insert(Point2::new(p.x, p.y)).ok()?;
        if owner.len() <= h.index() {
            owner.resize(h.index() + 1, None);
        }
        owner[h.index()].get_or_insert(i);
        handle.push(h);
    }
    let mut start = 0;
    for r in rings {
        for k in 0..r.len() {
            let (a, b) = (handle[start + k], handle[start + (k + 1) % r.len()]);
            if a != b && cdt.can_add_constraint(a, b) {
                cdt.add_constraint(a, b);
            }
        }
        start += r.len();
    }
    // the cut lines inside the shape: between neighbouring corners on each line
    for &c in cuts {
        let perp = axis.perp();
        let mut on: Vec<usize> = (0..points.len()).filter(|&i| (points[i].dot(axis) - c).abs() < 1e-6).collect();
        on.sort_by(|&a, &b| points[a].dot(perp).total_cmp(&points[b].dot(perp)));
        for w in on.windows(2) {
            let mid = (points[w[0]] + points[w[1]]) * 0.5;
            if points[w[0]].distance(points[w[1]]) > 1e-6 && inside_shape(rings, mid) && handle[w[0]] != handle[w[1]] && cdt.can_add_constraint(handle[w[0]], handle[w[1]]) {
                cdt.add_constraint(handle[w[0]], handle[w[1]]);
            }
        }
    }
    let mut tris = Vec::new();
    for f in cdt.inner_faces() {
        let vs = f.vertices();
        let idx: Option<Vec<usize>> = vs.iter().map(|v| owner.get(v.fix().index()).copied().flatten()).collect();
        let Some(idx) = idx else { continue };
        let (a, b, c) = (points[idx[0]], points[idx[1]], points[idx[2]]);
        if !inside_shape(rings, (a + b + c) / 3.0) {
            continue;
        }
        let s = (b - a).perp_dot(c - a);
        if s.abs() < 1e-12 {
            continue;
        }
        tris.push(if s > 0.0 { [idx[0], idx[1], idx[2]] } else { [idx[0], idx[2], idx[1]] });
    }
    Some(Tris { points, tris })
}

/// Triangles (counter-clockwise) gathered into the polygons they make: the edge-joined groups
/// with one boundary each become one polygon (their corners in order, straight ones kept),
/// others stay triangles.
pub fn merge_triangles(tris: &[[usize; 3]], group: impl Fn(usize) -> usize) -> Vec<(usize, Vec<usize>)> {
    use std::collections::HashMap;
    let mut edge_tri: HashMap<(usize, usize), usize> = HashMap::new();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            edge_tri.insert((t[k], t[(k + 1) % 3]), i);
        }
    }
    // groups: joined over shared edges within the same group number
    let mut comp = vec![usize::MAX; tris.len()];
    let mut comps: Vec<Vec<usize>> = Vec::new();
    for s in 0..tris.len() {
        if comp[s] != usize::MAX {
            continue;
        }
        let id = comps.len();
        comp[s] = id;
        let mut list = vec![s];
        let mut i = 0;
        while i < list.len() {
            let t = tris[list[i]];
            i += 1;
            for k in 0..3 {
                if let Some(&o) = edge_tri.get(&(t[(k + 1) % 3], t[k])) {
                    if comp[o] == usize::MAX && group(o) == group(s) {
                        comp[o] = id;
                        list.push(o);
                    }
                }
            }
        }
        comps.push(list);
    }
    let mut out = Vec::new();
    for list in comps {
        let g = group(list[0]);
        let inside: std::collections::HashSet<usize> = list.iter().copied().collect();
        let mut next: HashMap<usize, usize> = HashMap::new();
        let mut pinched = false;
        for &ti in &list {
            let t = tris[ti];
            for k in 0..3 {
                let (a, b) = (t[k], t[(k + 1) % 3]);
                let shared = edge_tri.get(&(b, a)).is_some_and(|o| inside.contains(o));
                if !shared && next.insert(a, b).is_some() {
                    pinched = true;
                }
            }
        }
        let polygon = (!pinched).then(|| {
            let &first = next.keys().min()?;
            let mut ring = vec![first];
            let mut cur = next[&first];
            while cur != first {
                if ring.len() > next.len() {
                    return None;
                }
                ring.push(cur);
                cur = *next.get(&cur)?;
            }
            (ring.len() == next.len()).then_some(ring)
        });
        match polygon.flatten() {
            Some(ring) => out.push((g, ring)),
            None => out.extend(list.iter().map(|&t| (g, tris[t].to_vec()))),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(w: f64, h: f64) -> Vec<DVec2> {
        vec![DVec2::new(0.0, 0.0), DVec2::new(w, 0.0), DVec2::new(w, h), DVec2::new(0.0, h)]
    }

    #[test]
    fn cleaning_drops_straight_corners_and_doubles() {
        let r = vec![DVec2::new(0.0, 0.0), DVec2::new(5.0, 0.0), DVec2::new(10.0, 0.001), DVec2::new(10.0, 10.0), DVec2::new(10.0, 10.01), DVec2::new(0.0, 10.0)];
        let c = clean(&r, 0.05, 1.0).unwrap();
        assert_eq!(c.len(), 4, "{c:?}");
        assert!((area(&c) - 100.0).abs() < 0.1);
    }

    #[test]
    fn the_bounding_box_lies_along_the_long_side() {
        let r: Vec<DVec2> = rect(20.0, 8.0).into_iter().map(|p| DVec2::from_angle(0.5).rotate(p)).collect();
        let o = obb(&r);
        assert!((o.half_long - 10.0).abs() < 1e-6 && (o.half_short - 4.0).abs() < 1e-6);
        assert!(o.long.dot(DVec2::from_angle(0.5)).abs() > 0.9999);
    }

    #[test]
    fn a_courtyard_cut_along_a_line_comes_back_as_polygons() {
        let outer = rect(20.0, 20.0);
        let hole: Vec<DVec2> = vec![DVec2::new(5.0, 5.0), DVec2::new(5.0, 15.0), DVec2::new(15.0, 15.0), DVec2::new(15.0, 5.0)];
        let rings = insert_cuts(&[outer, hole], DVec2::Y, &[10.0]);
        assert_eq!(rings[0].len(), 6);
        let t = triangulate(&rings, DVec2::Y, &[10.0]).unwrap();
        let total: f64 = t.tris.iter().map(|k| area(&[t.points[k[0]], t.points[k[1]], t.points[k[2]]])).sum();
        assert!((total - 300.0).abs() < 1e-6, "{total}");
        // two halves, each a U round the courtyard: one polygon each
        let side = |i: usize| ((t.points[t.tris[i][0]] + t.points[t.tris[i][1]] + t.points[t.tris[i][2]]) / 3.0).y > 10.0;
        let polys = merge_triangles(&t.tris, |i| side(i) as usize);
        assert_eq!(polys.len(), 2, "{polys:?}");
        for (_, p) in &polys {
            let pts: Vec<DVec2> = p.iter().map(|&i| t.points[i]).collect();
            assert!((area(&pts) - 150.0).abs() < 1e-6);
        }
    }
}
