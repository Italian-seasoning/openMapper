//! The straight skeleton of a footprint (with courtyards): every edge moved inward at the same
//! speed, the corners following, until nothing is left. Where the corners go is a hipped
//! roof's hips and ridges; the area each edge sweeps is its roof face, and the time a point is
//! reached is its height over the eaves (times the roof's slope).
//!
//! The wavefront is simulated event by event (Felkel and Obdržálek): an edge shrinking to
//! nothing (its two corners meet), a reflex corner running into an edge (the front splits,
//! or a courtyard's front joins the outer one). Every event is searched for afresh each step
//! (footprints have tens of corners, not thousands), which keeps it simple and robust.

use glam::DVec2;

const EPS: f64 = 1e-7;

/// A skeleton: its nodes (where, and when the front got there) and, for each edge of the
/// rings in order, the face it sweeps (node numbers, counter-clockwise, its own edge first).
#[derive(Debug, Clone)]
pub struct Skeleton {
    pub nodes: Vec<(DVec2, f64)>,
    pub faces: Vec<Vec<usize>>,
}

struct Edge {
    a: DVec2,
    d: DVec2,
    n: DVec2,
}

#[derive(Clone, Copy)]
struct Vert {
    p: DVec2,
    t0: f64,
    w: DVec2,
    /// The edges before and after it, and whether they face each other (no speed).
    el: usize,
    er: usize,
    flat: bool,
    node: usize,
    prev: usize,
    next: usize,
    alive: bool,
}

struct Front {
    e: Vec<Edge>,
    v: Vec<Vert>,
    nodes: Vec<(DVec2, f64)>,
    segs: Vec<(usize, usize, usize)>,
    t: f64,
}

enum Event {
    Edge(usize),
    Split(usize, usize),
}

impl Front {
    fn pos(&self, i: usize) -> DVec2 {
        let v = &self.v[i];
        v.p + v.w * (self.t - v.t0)
    }

    fn pos_at(&self, i: usize, t: f64) -> DVec2 {
        let v = &self.v[i];
        v.p + v.w * (t - v.t0)
    }

    fn node(&mut self, p: DVec2) -> usize {
        self.nodes.push((p, self.t));
        self.nodes.len() - 1
    }

    fn seg(&mut self, e: usize, a: usize, b: usize) {
        if a != b {
            self.segs.push((e, a, b));
        }
    }

    /// The corner `i` ends at node `n`.
    fn kill(&mut self, i: usize, n: usize) {
        let v = self.v[i];
        self.seg(v.el, v.node, n);
        self.seg(v.er, v.node, n);
        self.v[i].alive = false;
    }

    fn speed(&self, el: usize, er: usize) -> Option<DVec2> {
        let (na, nb) = (self.e[el].n, self.e[er].n);
        let den = 1.0 + na.dot(nb);
        (den > 1e-9).then(|| (na + nb) / den)
    }

    /// A new corner at node `node` between `prev` and `next`.
    fn spawn(&mut self, node: usize, el: usize, er: usize, prev: usize, next: usize) -> usize {
        let w = self.speed(el, er);
        let i = self.v.len();
        self.v.push(Vert { p: self.nodes[node].0, t0: self.t, w: w.unwrap_or(DVec2::ZERO), el, er, flat: w.is_none(), node, prev, next, alive: true });
        self.v[prev].next = i;
        self.v[next].prev = i;
        i
    }

    fn reflex(&self, i: usize) -> bool {
        let v = &self.v[i];
        self.e[v.el].d.perp_dot(self.e[v.er].d) < -1e-9
    }

    /// Tidy round a new corner: a front of two corners is a ridge, a corner between two edges
    /// facing each other slides back along them to the nearer neighbour.
    fn fix(&mut self, mut x: usize) {
        for _ in 0..self.v.len() + 8 {
            if !self.v[x].alive {
                return;
            }
            let (p, q) = (self.v[x].prev, self.v[x].next);
            if p == x {
                self.v[x].alive = false;
                return;
            }
            if p == q {
                // two corners: the ridge between them
                let m = self.node(self.pos(p));
                let n = self.v[x].node;
                self.kill(p, m);
                let v = self.v[x];
                self.seg(v.el, n, m);
                self.seg(v.er, n, m);
                self.v[x].alive = false;
                return;
            }
            if !self.v[x].flat {
                return;
            }
            let xp = self.pos(x);
            let (pp, qp) = (self.pos(p), self.pos(q));
            let (dp, dq) = (xp.distance(pp), xp.distance(qp));
            let v = self.v[x];
            if (dp - dq).abs() < 1e-6 {
                let m = self.node(qp);
                self.seg(v.el, v.node, m);
                self.seg(v.er, v.node, m);
                self.v[x].alive = false;
                let (pv, qv) = (self.v[p], self.v[q]);
                self.kill(p, m);
                self.kill(q, m);
                if pv.prev == q {
                    return;
                }
                x = self.spawn(m, pv.el, qv.er, pv.prev, qv.next);
            } else if dq < dp {
                let m = self.node(qp);
                self.seg(v.el, v.node, m);
                self.seg(v.er, v.node, m);
                self.v[x].alive = false;
                let qv = self.v[q];
                self.kill(q, m);
                x = self.spawn(m, v.el, qv.er, p, qv.next);
            } else {
                let m = self.node(pp);
                self.seg(v.el, v.node, m);
                self.seg(v.er, v.node, m);
                self.v[x].alive = false;
                let pv = self.v[p];
                self.kill(p, m);
                x = self.spawn(m, pv.el, v.er, pv.prev, q);
            }
        }
    }

    fn next_event(&self) -> Option<(f64, Event)> {
        let mut best: Option<(f64, Event)> = None;
        let offer = |dt: f64, ev: Event, best: &mut Option<(f64, Event)>| {
            // (an edge event wins a tie: it is the simpler one)
            let better = match best {
                None => true,
                Some((b, Event::Edge(_))) => dt < *b - 1e-9,
                Some((b, Event::Split(..))) => dt < *b - 1e-9 || (matches!(ev, Event::Edge(_)) && dt < *b + 1e-9),
            };
            if better {
                *best = Some((dt, ev));
            }
        };
        let alive: Vec<usize> = (0..self.v.len()).filter(|&i| self.v[i].alive).collect();
        for &i in &alive {
            let j = self.v[i].next;
            let (pi, pj) = (self.pos(i), self.pos(j));
            let d = self.e[self.v[i].er].d;
            if pi.distance(pj) < 1e-6 {
                offer(0.0, Event::Edge(i), &mut best);
            } else {
                let len = (pj - pi).dot(d);
                let rate = (self.v[j].w - self.v[i].w).dot(d);
                if rate < -1e-12 {
                    let dt = (-len / rate).max(0.0);
                    offer(dt, Event::Edge(i), &mut best);
                }
            }
            if !self.reflex(i) || self.v[i].flat {
                continue;
            }
            let wi = self.v[i].w;
            for &a in &alive {
                let b = self.v[a].next;
                if a == i || b == i {
                    continue;
                }
                let e = &self.e[self.v[a].er];
                let d0 = (pi - e.a).dot(e.n) - self.t;
                let c = 1.0 - wi.dot(e.n);
                if c <= 1e-9 || d0 < -1e-6 {
                    continue;
                }
                let dt = (d0 / c).max(0.0);
                if best.as_ref().is_some_and(|b| dt > b.0 + 1e-9) {
                    continue;
                }
                let h = pi + wi * dt;
                let (pa, pb) = (self.pos_at(a, self.t + dt), self.pos_at(b, self.t + dt));
                let len = (pb - pa).dot(e.d);
                let s = (h - pa).dot(e.d);
                if len < -1e-6 || s < -1e-6 || s > len + 1e-6 {
                    continue;
                }
                offer(dt, Event::Split(i, a), &mut best);
            }
        }
        best
    }

    fn run(&mut self) -> Option<()> {
        let limit = 40 * self.v.len() + 100;
        for _ in 0..limit {
            if !self.v.iter().any(|v| v.alive) {
                return Some(());
            }
            let (dt, ev) = self.next_event()?;
            self.t += dt;
            match ev {
                Event::Edge(i) => {
                    let j = self.v[i].next;
                    let n = self.node((self.pos(i) + self.pos(j)) * 0.5);
                    let (vi, vj) = (self.v[i], self.v[j]);
                    self.kill(i, n);
                    self.kill(j, n);
                    if vj.next == i {
                        continue;
                    }
                    if vi.prev == vj.next {
                        // a triangle: it closes at one point, or leaves a ridge to its third corner
                        let k = vi.prev;
                        let pk = self.pos(k);
                        if pk.distance(self.nodes[n].0) < 1e-5 {
                            self.kill(k, n);
                        } else {
                            let m = self.node(pk);
                            self.kill(k, m);
                            self.seg(vi.el, n, m);
                            self.seg(vj.er, n, m);
                        }
                        continue;
                    }
                    let x = self.spawn(n, vi.el, vj.er, vi.prev, vj.next);
                    self.fix(x);
                }
                Event::Split(i, a) => {
                    let b = self.v[a].next;
                    let e = self.v[a].er;
                    let n = self.node(self.pos(i));
                    let vi = self.v[i];
                    self.kill(i, n);
                    // (the same rewiring splits one front in two, or joins a courtyard's to it)
                    let x1 = self.spawn(n, vi.el, e, vi.prev, b);
                    let x2 = self.spawn(n, e, vi.er, a, vi.next);
                    self.fix(x1);
                    if self.v[x2].alive {
                        self.fix(x2);
                    }
                }
            }
        }
        None
    }
}

/// The skeleton of the rings (the first counter-clockwise, courtyards clockwise, cleaned:
/// no repeated or straight corners). None where it cannot be made cleanly.
pub fn skeleton(rings: &[Vec<DVec2>]) -> Option<Skeleton> {
    let mut f = Front { e: Vec::new(), v: Vec::new(), nodes: Vec::new(), segs: Vec::new(), t: 0.0 };
    let mut starts = Vec::new();
    for r in rings {
        let s = f.e.len();
        starts.push(s);
        let n = r.len();
        if n < 3 {
            return None;
        }
        for i in 0..n {
            let d = (r[(i + 1) % n] - r[i]).normalize_or_zero();
            if d == DVec2::ZERO {
                return None;
            }
            f.e.push(Edge { a: r[i], d, n: d.perp() });
            f.nodes.push((r[i], 0.0));
        }
        for i in 0..n {
            let el = s + (i + n - 1) % n;
            let er = s + i;
            let w = f.speed(el, er)?;
            f.v.push(Vert { p: r[i], t0: 0.0, w, el, er, flat: false, node: s + i, prev: s + (i + n - 1) % n, next: s + (i + 1) % n, alive: true });
        }
    }
    f.run()?;
    // each edge's face: from its end round its segments back to its start
    let mut faces = Vec::with_capacity(f.e.len());
    let mut by_edge: Vec<Vec<(usize, usize)>> = vec![Vec::new(); f.e.len()];
    for &(e, a, b) in &f.segs {
        by_edge[e].push((a, b));
    }
    for (ri, r) in rings.iter().enumerate() {
        let s = starts[ri];
        for i in 0..r.len() {
            let (a, b) = (s + i, s + (i + 1) % r.len());
            let segs = &by_edge[s + i];
            let mut used = vec![false; segs.len()];
            let mut ring = vec![a, b];
            let mut cur = b;
            loop {
                let k = (0..segs.len()).find(|&k| !used[k] && (segs[k].0 == cur || segs[k].1 == cur))?;
                used[k] = true;
                let nx = if segs[k].0 == cur { segs[k].1 } else { segs[k].0 };
                if nx == a {
                    break;
                }
                ring.push(nx);
                cur = nx;
                if ring.len() > segs.len() + 2 {
                    return None;
                }
            }
            faces.push(ring);
        }
    }
    let sk = Skeleton { nodes: f.nodes, faces };
    // (the faces must tile the footprint exactly)
    let total: f64 = rings.iter().map(|r| super::poly::area(r)).sum();
    let mut sum = 0.0;
    for face in &sk.faces {
        let pts: Vec<DVec2> = face.iter().map(|&n| sk.nodes[n].0).collect();
        let a = super::poly::area(&pts);
        if a < -1e-6 * total.abs().max(1.0) {
            return None;
        }
        sum += a;
    }
    ((sum - total).abs() <= total.abs() * 1e-4 + 1e-6 && sk.nodes.iter().all(|n| n.1 >= -EPS && n.0.is_finite())).then_some(sk)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(p: &[(f64, f64)]) -> Vec<DVec2> {
        p.iter().map(|&(x, y)| DVec2::new(x, y)).collect()
    }

    fn top(s: &Skeleton) -> f64 {
        s.nodes.iter().map(|n| n.1).fold(0.0, f64::max)
    }

    #[test]
    fn a_rectangle_has_a_ridge_in_the_middle() {
        let s = skeleton(&[ring(&[(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)])]).unwrap();
        assert!((top(&s) - 5.0).abs() < 1e-9);
        assert_eq!(s.faces.len(), 4);
        // the long sides are trapezoids, the short ones triangles
        let sizes: Vec<usize> = s.faces.iter().map(|f| f.iter().map(|&n| s.nodes[n].0).fold(Vec::<DVec2>::new(), |mut v, p| {
            if !v.iter().any(|q| q.distance(p) < 1e-6) {
                v.push(p);
            }
            v
        }).len()).collect();
        assert_eq!(sizes, vec![4, 3, 4, 3]);
    }

    #[test]
    fn a_square_is_a_pyramid() {
        let s = skeleton(&[ring(&[(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)])]).unwrap();
        assert!((top(&s) - 5.0).abs() < 1e-9);
    }

    #[test]
    fn an_l_and_a_t_and_a_courtyard() {
        let l = ring(&[(0.0, 0.0), (20.0, 0.0), (20.0, 8.0), (8.0, 8.0), (8.0, 20.0), (0.0, 20.0)]);
        let s = skeleton(&[l]).unwrap();
        assert!((top(&s) - 4.0).abs() < 1e-6, "{}", top(&s));
        let t = ring(&[(0.0, 0.0), (30.0, 0.0), (30.0, 8.0), (19.0, 8.0), (19.0, 25.0), (11.0, 25.0), (11.0, 8.0), (0.0, 8.0)]);
        let s = skeleton(&[t]).unwrap();
        assert!((top(&s) - 4.0).abs() < 1e-6);
        let outer = ring(&[(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)]);
        let hole = ring(&[(10.0, 10.0), (10.0, 20.0), (20.0, 20.0), (20.0, 10.0)]);
        let s = skeleton(&[outer, hole]).unwrap();
        assert!((top(&s) - 5.0).abs() < 1e-6, "{}", top(&s));
        assert_eq!(s.faces.len(), 8);
    }

    #[test]
    fn odd_shapes_come_out_whole() {
        // a U, a stair, a skewed quad
        for r in [
            ring(&[(0.0, 0.0), (30.0, 0.0), (30.0, 20.0), (22.0, 20.0), (22.0, 8.0), (8.0, 8.0), (8.0, 20.0), (0.0, 20.0)]),
            ring(&[(0.0, 0.0), (30.0, 0.0), (30.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0), (10.0, 30.0), (0.0, 30.0)]),
            ring(&[(0.0, 0.0), (25.0, 3.0), (22.0, 14.0), (2.0, 11.0)]),
            ring(&[(0.0, 0.0), (12.0, 0.0), (12.0, 5.0), (7.0, 5.0), (7.0, 6.0), (12.0, 6.0), (12.0, 12.0), (0.0, 12.0)]),
        ] {
            assert!(skeleton(&[r.clone()]).is_some(), "{r:?}");
        }
    }
}
