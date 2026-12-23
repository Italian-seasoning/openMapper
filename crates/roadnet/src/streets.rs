//! Stage B — streets. The graph's road edges chained into streets (one street from junction
//! to junction), the two carriageways of a divided road made one street with a median,
//! roundabouts found and fitted as circles, slip roads marked, sidewalks drawn as separate
//! footways taken into their street, and the footpath network kept apart from the roads.
//!
//! Owner: the topology agent. See `docs/roadnet.md` for the contract.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geom::{self, Bbox, V2};
use crate::input::{Input, Tags};
use crate::topo::{Edge, Graph, Kind};

/// What OSM says about a sidewalk on one side of a street.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Sidewalk {
    /// Nothing said: the style decides.
    #[default]
    Unknown,
    /// None there.
    No,
    /// There, this wide when known (from `sidewalk:*:width` or a separate footway's distance).
    Yes(Option<f64>),
}

/// A street node: a junction, a dead end, or where a street leaves the map.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SNode {
    pub at: V2,
    /// The graph nodes it stands for (a divided road's two carriageways meet a cross street
    /// at two or four graph nodes: one street node).
    pub graph: Vec<usize>,
    pub signals: bool,
    pub crossing: bool,
    pub mini_roundabout: bool,
    pub map_edge: bool,
}

/// One street from node to node.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Street {
    pub from: usize,
    pub to: usize,
    /// The axis from `from` to `to` (both nodes' points included); a divided street's axis
    /// runs down the middle of its median.
    pub axis: Vec<V2>,
    pub kind: Kind,
    pub link: bool,
    /// One way from → to.
    pub oneway: bool,
    /// A divided street: the distance between its two carriageways' axes (m). None: one
    /// carriageway.
    pub divided: Option<f64>,
    /// Lanes forward and back as tagged (a divided street: each carriageway's); None: not
    /// tagged.
    pub lanes: Option<(u8, u8)>,
    /// `width=*` (kerb to kerb), when tagged.
    pub width: Option<f64>,
    /// Sidewalks left and right (looking from → to).
    pub sidewalk: [Sidewalk; 2],
    /// Part of a roundabout's ring (index into [`StreetNet::rings`]); the ring is built as a
    /// junction, so such streets are not laid as roads.
    pub ring: Option<usize>,
    pub layer: i8,
    pub bridge: bool,
    pub tunnel: bool,
    /// `lit=yes`.
    pub lit: Option<bool>,
    /// `surface=*` (asphalt, concrete, paving_stones, sett, gravel...).
    pub surface: String,
    /// `maxspeed` in km/h when tagged.
    pub maxspeed: Option<f64>,
    pub name: String,
    /// The OSM ways it is made of.
    pub ways: Vec<i64>,
    /// The tags of its first way (for anything else a later stage wants to read).
    pub tags: Tags,
}

/// A roundabout fitted as a circle.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Ring {
    pub centre: V2,
    /// The ring road's axis radius (m).
    pub radius: f64,
    pub lanes: u8,
    pub kind: Kind,
    /// The street node at the centre that stands for it: every street that ran onto the
    /// ring ends at this node (its axis brought on to the centre along its last stretch).
    pub node: usize,
    pub ways: Vec<i64>,
}

/// A footpath (not a sidewalk: those are part of their streets).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PathLine {
    pub pts: Vec<V2>,
    pub kind: Kind,
    /// Crosses a carriageway (`footway=crossing`): a zebra there, not a path.
    pub crossing: bool,
    pub layer: i8,
    pub bridge: bool,
    pub tunnel: bool,
    pub way: i64,
}

/// A slip road meeting its main road at a shallow angle (a merge or a diverge).
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Merge {
    pub node: usize,
    /// The main road's street coming in to the node and going on from it.
    pub main_in: usize,
    pub main_out: usize,
    /// The slip road.
    pub ramp: usize,
    /// The slip road leaves the main road here (else it joins it).
    pub diverge: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct StreetNet {
    pub nodes: Vec<SNode>,
    pub streets: Vec<Street>,
    pub rings: Vec<Ring>,
    pub merges: Vec<Merge>,
    pub paths: Vec<PathLine>,
    /// What was dropped or simplified, and the counts (for the log).
    #[serde(default)]
    pub notes: Vec<String>,
}

impl StreetNet {
    /// The streets at each node, with which end is there: (street, at_end).
    pub fn incidence(&self) -> Vec<Vec<(usize, bool)>> {
        let mut v = vec![Vec::new(); self.nodes.len()];
        for (i, s) in self.streets.iter().enumerate() {
            if s.ring.is_some() {
                continue;
            }
            v[s.from].push((i, false));
            v[s.to].push((i, true));
        }
        v
    }
}

// ---------------------------------------------------------------------------------------------
// Tunables (metres, degrees).

/// Divided roads: the carriageways' axes this far apart.
const DIV_MIN: f64 = 5.0;
/// Two one-way ways running opposite closer than [`DIV_MIN`] (down to this) are one two-way
/// road drawn as two.
const PAIR_MIN: f64 = 1.0;
/// Streets on one level never run closer than this to each other...
const CLOSE: f64 = 3.0;
/// ...over more than this (m).
const CLOSE_LEN: f64 = 10.0;
/// Two streets parting closer than this to the next node of one: that one is laid along the
/// other all the way, rather than a fork crowded in just before that node (m).
const FORK_ROOM: f64 = 20.0;
const DIV_MAX: f64 = 40.0;
/// Divided roads: running opposite within this.
const DIV_ANGLE: f64 = 20.0;
/// Divided roads: the part of the shorter carriageway that must have the other beside it.
const DIV_SHARE: f64 = 0.6;
/// Sampling step along lines.
const STEP: f64 = 3.0;
/// Junction nodes on a divided road's two carriageways closer than this along it are one.
const CLUSTER: f64 = 6.0;
/// Merges: the slip road meets its main road at less than this.
const MERGE_ANGLE: f64 = 35.0;
/// Rings: the fitted circle's rms residual at most this share of its radius, radius in range.
const RING_RESIDUAL: f64 = 0.12;
const RING_MIN: f64 = 6.0;
const RING_MAX: f64 = 70.0;

/// The street's tags as later stages read them: lanes, width, sidewalks...
#[derive(Clone, Debug, Default)]
struct Info {
    lanes: Option<(u8, u8)>,
    width: Option<f64>,
    sidewalk: [Sidewalk; 2],
    lit: Option<bool>,
    surface: String,
    maxspeed: Option<f64>,
    name: String,
    tags: Tags,
}

impl Info {
    /// Seen from the other end.
    fn reversed(&self) -> Info {
        let mut i = self.clone();
        i.lanes = i.lanes.map(|(f, b)| (b, f));
        i.sidewalk.swap(0, 1);
        i
    }
}

fn tag<'a>(t: &'a Tags, k: &str) -> &'a str {
    t.get(k).map(|s| s.as_str()).unwrap_or("")
}

/// A number at the start of a tag's value (`"7.5 m"`, `"3,5"`).
fn num(v: &str) -> Option<f64> {
    let v = v.trim().replace(',', ".");
    let end = v.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(v.len());
    v[..end].parse::<f64>().ok().filter(|x| x.is_finite() && *x >= 0.0)
}

fn count(v: &str) -> Option<u8> {
    num(v).filter(|x| *x >= 1.0 && *x <= 12.0).map(|x| x.round() as u8)
}

/// `maxspeed=*` in km/h (numbers, mph, and the usual implicit values).
fn maxspeed(v: &str) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    if let Some(x) = num(v) {
        return Some(if v.contains("mph") { x * 1.609 } else { x }).filter(|x| *x > 0.0);
    }
    let ru = v.starts_with("RU:") || v.starts_with("BY:") || v.starts_with("UA:");
    if v.contains("living_street") {
        Some(20.0)
    } else if v.contains("urban") {
        Some(if ru { 60.0 } else { 50.0 })
    } else if v.contains("rural") {
        Some(90.0)
    } else if v.contains("motorway") {
        Some(if ru { 110.0 } else { 130.0 })
    } else if v.contains("walk") {
        Some(7.0)
    } else {
        None
    }
}

/// The sidewalks a way's tags say (left, right looking along the way).
fn sidewalks(t: &Tags) -> [Sidewalk; 2] {
    let said = |v: &str| match v {
        "yes" | "both" | "separate" => Some(Sidewalk::Yes(None)),
        "no" | "none" => Some(Sidewalk::No),
        _ => None,
    };
    let mut s = match tag(t, "sidewalk") {
        "both" | "yes" | "separate" => [Sidewalk::Yes(None); 2],
        "left" => [Sidewalk::Yes(None), Sidewalk::No],
        "right" => [Sidewalk::No, Sidewalk::Yes(None)],
        "no" | "none" => [Sidewalk::No; 2],
        _ => [Sidewalk::Unknown; 2],
    };
    if let Some(v) = said(tag(t, "sidewalk:both")) {
        s = [v; 2];
    }
    for (i, side) in ["left", "right"].iter().enumerate() {
        if let Some(v) = said(tag(t, &format!("sidewalk:{side}"))) {
            s[i] = v;
        }
    }
    let both_w = num(tag(t, "sidewalk:both:width")).or(num(tag(t, "sidewalk:width")));
    for (i, side) in ["left", "right"].iter().enumerate() {
        if let Some(w) = num(tag(t, &format!("sidewalk:{side}:width"))).or(both_w).filter(|w| *w > 0.3 && *w < 15.0) {
            if s[i] != Sidewalk::No {
                s[i] = Sidewalk::Yes(Some(w));
            }
        }
    }
    s
}

/// What an edge's tags say, seen along it (a → b).
fn edge_info(e: &Edge) -> Info {
    let t = &e.tags;
    let lanes = if e.oneway {
        count(tag(t, "lanes:forward")).or(count(tag(t, "lanes"))).map(|n| (n, 0))
    } else {
        let (f, b, n) = (count(tag(t, "lanes:forward")), count(tag(t, "lanes:backward")), count(tag(t, "lanes")));
        match (f, b, n) {
            (Some(f), Some(b), _) => Some((f, b)),
            (Some(f), None, Some(n)) => Some((f, n.saturating_sub(f).max(1))),
            (None, Some(b), Some(n)) => Some((n.saturating_sub(b).max(1), b)),
            (Some(f), None, None) => Some((f, f)),
            (None, Some(b), None) => Some((b, b)),
            (None, None, Some(n)) => Some((n.div_ceil(2), (n / 2).max(1))),
            _ => None,
        }
    };
    Info {
        lanes,
        width: num(tag(t, "width")).filter(|w| *w >= 2.0 && *w <= 60.0),
        sidewalk: sidewalks(t),
        lit: match tag(t, "lit") {
            "yes" | "24/7" | "automatic" | "sunset-sunrise" => Some(true),
            "no" | "disused" => Some(false),
            _ => None,
        },
        surface: tag(t, "surface").to_string(),
        maxspeed: maxspeed(tag(t, "maxspeed")),
        name: tag(t, "name").to_string(),
        tags: t.clone(),
    }
}

/// A chain of road edges between two places where the road changes (a junction, an end, a
/// change of kind): what a street is before divided roads, rings and drops are made.
#[derive(Clone, Debug)]
struct Chain {
    /// Its ends: graph nodes, or nodes made here (numbered on from the graph's).
    a: usize,
    b: usize,
    pts: Vec<V2>,
    len: f64,
    kind: Kind,
    link: bool,
    oneway: bool,
    roundabout: bool,
    layer: i8,
    bridge: bool,
    tunnel: bool,
    /// What its longest edge's tags say, seen along the chain.
    info: Info,
    ways: Vec<i64>,
    role: Role,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Plain,
    Ring(usize),
    /// One carriageway of a divided road (index of the corridor).
    Side(usize),
    /// Dropped (a U-turn connector, a median piece).
    Gone,
}

impl Chain {
    fn level(&self) -> (i8, bool, bool) {
        (self.layer, self.bridge, self.tunnel)
    }
    fn reference(&self) -> &str {
        tag(&self.info.tags, "ref")
    }
}

/// The graph's road edges chained through the nodes where exactly two road edges meet and
/// agree (kind, link, roundabout, one-way sense, layer, bridge, tunnel). Paths are not
/// counted: a footway touching a road never breaks it.
fn chains(g: &Graph) -> Vec<Chain> {
    let inc = g.incidence();
    let road_inc: Vec<Vec<usize>> = inc.iter().map(|v| v.iter().copied().filter(|&e| g.edges[e].kind.is_road()).collect()).collect();
    let same = |x: &Edge, y: &Edge| (x.kind, x.link, x.roundabout, x.oneway, x.layer, x.bridge, x.tunnel) == (y.kind, y.link, y.roundabout, y.oneway, y.layer, y.bridge, y.tunnel);
    // the edge the road runs on along from (e, rev) at its head (forward) or tail
    let next = |e: usize, rev: bool, forward: bool| -> Option<(usize, bool)> {
        let ed = &g.edges[e];
        let (tail, head) = if rev { (ed.b, ed.a) } else { (ed.a, ed.b) };
        let n = if forward { head } else { tail };
        if road_inc[n].len() != 2 || g.nodes[n].map_edge || g.nodes[n].mini_roundabout {
            return None;
        }
        let f = if road_inc[n][0] == e { road_inc[n][1] } else { road_inc[n][0] };
        let fe = &g.edges[f];
        if f == e || !same(ed, fe) {
            return None;
        }
        let frev = if forward { fe.a != n } else { fe.b != n };
        if ed.oneway && (frev || rev) {
            return None;
        }
        Some((f, frev))
    };
    let mut seen = vec![false; g.edges.len()];
    let mut out = Vec::new();
    for e0 in 0..g.edges.len() {
        if seen[e0] || !g.edges[e0].kind.is_road() {
            continue;
        }
        seen[e0] = true;
        let mut list: std::collections::VecDeque<(usize, bool)> = std::collections::VecDeque::from([(e0, false)]);
        let mut cur = (e0, false);
        while let Some(n) = next(cur.0, cur.1, true) {
            if seen[n.0] {
                break;
            }
            seen[n.0] = true;
            list.push_back(n);
            cur = n;
        }
        let mut cur = (e0, false);
        while let Some(n) = next(cur.0, cur.1, false) {
            if seen[n.0] {
                break;
            }
            seen[n.0] = true;
            list.push_front(n);
            cur = n;
        }
        let mut pts: Vec<V2> = Vec::new();
        for &(e, rev) in &list {
            let p = &g.edges[e].pts;
            let it: Box<dyn Iterator<Item = &V2>> = if rev { Box::new(p.iter().rev()) } else { Box::new(p.iter()) };
            for q in it {
                if pts.last().is_none_or(|l: &V2| (*l - *q).length() > 1e-6) {
                    pts.push(*q);
                }
            }
        }
        if pts.len() < 2 {
            continue;
        }
        let ends = |(e, rev): (usize, bool)| if rev { (g.edges[e].b, g.edges[e].a) } else { (g.edges[e].a, g.edges[e].b) };
        let (a, b) = (ends(list[0]).0, ends(list[list.len() - 1]).1);
        let &(main, main_rev) = list.iter().max_by(|x, y| geom::length(&g.edges[x.0].pts).total_cmp(&geom::length(&g.edges[y.0].pts)).then(y.0.cmp(&x.0))).unwrap_or(&list[0]);
        let e = &g.edges[main];
        let info = if main_rev { edge_info(e).reversed() } else { edge_info(e) };
        let mut ways: Vec<i64> = Vec::new();
        for &(e, _) in &list {
            if !ways.contains(&g.edges[e].way) {
                ways.push(g.edges[e].way);
            }
        }
        out.push(Chain {
            a,
            b,
            len: geom::length(&pts),
            pts,
            kind: e.kind,
            link: e.link,
            oneway: e.oneway,
            roundabout: e.roundabout,
            layer: e.layer,
            bridge: e.bridge,
            tunnel: e.tunnel,
            info,
            ways,
            role: Role::Plain,
        });
    }
    out
}

/// Union-find over node numbers that can grow.
#[derive(Clone, Debug, Default)]
struct Uf(Vec<usize>);

impl Uf {
    fn add(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[a.max(b)] = a.min(b);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Small geometry this stage needs.

/// The closest point of a polyline to `p`: (point, metres along, distance).
fn closest(line: &[V2], p: V2) -> (V2, f64, f64) {
    let mut best = (line.first().copied().unwrap_or(p), 0.0, f64::INFINITY);
    let mut s = 0.0;
    for w in line.windows(2) {
        let q = geom::closest_on_segment(p, w[0], w[1]);
        let d = (q - p).length();
        if d < best.2 {
            best = (q, s + (q - w[0]).length(), d);
        }
        s += (w[1] - w[0]).length();
    }
    best
}

/// Douglas–Peucker, the ends kept.
fn simplify(p: &[V2], tol: f64) -> Vec<V2> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let mut keep = vec![false; p.len()];
    keep[0] = true;
    keep[p.len() - 1] = true;
    let mut stack = vec![(0usize, p.len() - 1)];
    while let Some((i, j)) = stack.pop() {
        let (mut far, mut at) = (0.0, i);
        for k in i + 1..j {
            let d = geom::dist_to_segment(p[k], p[i], p[j]);
            if d > far {
                far = d;
                at = k;
            }
        }
        if far > tol {
            keep[at] = true;
            stack.push((i, at));
            stack.push((at, j));
        }
    }
    p.iter().zip(keep).filter(|(_, k)| *k).map(|(q, _)| *q).collect()
}

/// Points every `step` metres along a polyline (both ends included): (point, direction, along).
fn samples(p: &[V2], step: f64) -> Vec<(V2, V2, f64)> {
    let len = geom::length(p);
    let n = (len / step).ceil().max(1.0) as usize;
    (0..=n)
        .map(|i| {
            let s = len * i as f64 / n as f64;
            let (q, d) = geom::point_at(p, s);
            (q, d, s)
        })
        .collect()
}

/// Midpoint samples, `n` of them centred in equal parts (for "how much of it").
fn mid_samples(p: &[V2], step: f64) -> (Vec<(V2, V2)>, f64) {
    let len = geom::length(p);
    let n = (len / step).round().max(1.0) as usize;
    let w = len / n as f64;
    ((0..n).map(|i| geom::point_at(p, w * (i as f64 + 0.5))).collect(), w)
}

/// The circle through points (least squares, Kåsa): centre, radius, rms residual.
fn fit_circle(p: &[V2]) -> Option<(V2, f64, f64)> {
    if p.len() < 3 {
        return None;
    }
    let m = p.iter().copied().sum::<V2>() / p.len() as f64;
    let (mut sxx, mut sxy, mut syy, mut sx, mut sy, mut sz, mut sxz, mut syz) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let n = p.len() as f64;
    for q in p {
        let (x, y) = (q.x - m.x, q.y - m.y);
        let z = x * x + y * y;
        sxx += x * x;
        sxy += x * y;
        syy += y * y;
        sx += x;
        sy += y;
        sz += z;
        sxz += x * z;
        syz += y * z;
    }
    // [sxx sxy sx; sxy syy sy; sx sy n] (D E F) = -(sxz syz sz)
    let a = [[sxx, sxy, sx], [sxy, syy, sy], [sx, sy, n]];
    let r = [-sxz, -syz, -sz];
    let det = |m: [[f64; 3]; 3]| m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1]) - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0]) + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
    let d0 = det(a);
    if d0.abs() < 1e-9 {
        return None;
    }
    let col = |k: usize| {
        let mut b = a;
        for i in 0..3 {
            b[i][k] = r[i];
        }
        det(b) / d0
    };
    let (dd, ee, ff) = (col(0), col(1), col(2));
    let c = V2::new(-dd / 2.0, -ee / 2.0);
    let r2 = c.length_squared() - ff;
    if !(r2 > 0.0) {
        return None;
    }
    let rad = r2.sqrt();
    let rms = (p.iter().map(|q| ((*q - m - c).length() - rad).powi(2)).sum::<f64>() / n).sqrt();
    Some((c + m, rad, rms))
}

/// A polyline's start brought to `target`: moved along its own direction by extending or
/// trimming it, and across it by easing the first stretch over (never a kink at the end).
fn bring_start(axis: &mut Vec<V2>, target: V2) {
    if axis.len() < 2 {
        axis.insert(0, target);
        return;
    }
    let len = geom::length(axis);
    let p0 = axis[0];
    if (target - p0).length() < 1e-6 {
        axis[0] = target;
        return;
    }
    let dir = (geom::point_at(axis, len.min(6.0)).0 - p0).normalize_or(V2::Y);
    let along = (target - p0).dot(dir);
    let across = target - p0 - dir * along;
    let on_line = p0 + dir * along;
    if along < 0.0 {
        axis.insert(0, on_line);
    } else {
        // (points the new start passes are dropped)
        while axis.len() > 2 && (axis[1] - on_line).dot(dir) <= 0.05 {
            axis.remove(0);
        }
        axis[0] = on_line;
    }
    if across.length() > 1e-6 {
        let len = geom::length(axis);
        let ease = (across.length() * 3.0).clamp(8.0, 40.0).min(len * 0.5).max(1e-3);
        let mut s = 0.0;
        let mut prev = axis[0];
        for q in axis.iter_mut() {
            s += (*q - prev).length();
            prev = *q;
            if s >= ease {
                break;
            }
            let t = s / ease;
            let w = 1.0 - t * t * (3.0 - 2.0 * t);
            *q += across * w;
        }
    }
    axis[0] = target;
    axis.dedup_by(|a, b| (*a - *b).length() < 1e-6);
    if axis.len() < 2 {
        axis.push(target);
    }
}

fn bring_end(axis: &mut Vec<V2>, target: V2) {
    axis.reverse();
    bring_start(axis, target);
    axis.reverse();
}

// ---------------------------------------------------------------------------------------------
// Rings.

/// The roundabouts: closed cycles of roundabout chains lying on a circle. Each found ring's
/// chains get `Role::Ring`; returns the rings and the nodes of each.
fn find_rings(chains: &mut [Chain]) -> Vec<(Ring, Vec<usize>)> {
    let mut uf = Uf::default();
    let mut ids: BTreeMap<usize, usize> = BTreeMap::new();
    let mut id = |n: usize, uf: &mut Uf| *ids.entry(n).or_insert_with(|| uf.add());
    let ring_chains: Vec<usize> = (0..chains.len()).filter(|&c| chains[c].roundabout && chains[c].role == Role::Plain).collect();
    for &c in &ring_chains {
        let (a, b) = (id(chains[c].a, &mut uf), id(chains[c].b, &mut uf));
        uf.union(a, b);
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &c in &ring_chains {
        let r = uf.find(ids[&chains[c].a]);
        groups.entry(r).or_default().push(c);
    }
    let mut out = Vec::new();
    for group in groups.values() {
        // one cycle: each node one chain in and one out, all reached going round
        let mut outs: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        let mut ins: BTreeMap<usize, usize> = BTreeMap::new();
        for &c in group {
            outs.entry(chains[c].a).or_default().push(c);
            *ins.entry(chains[c].b).or_default() += 1;
        }
        if outs.values().any(|v| v.len() != 1) || ins.values().any(|&v| v != 1) || outs.len() != ins.len() {
            continue;
        }
        let mut order = vec![group[0]];
        let mut n = chains[group[0]].b;
        while n != chains[group[0]].a && order.len() <= group.len() {
            let Some(c) = outs.get(&n).map(|v| v[0]) else { break };
            order.push(c);
            n = chains[c].b;
        }
        if order.len() != group.len() || n != chains[group[0]].a {
            continue;
        }
        let pts: Vec<V2> = order.iter().flat_map(|&c| chains[c].pts.clone()).collect();
        let dense: Vec<V2> = samples(&pts, 1.0).into_iter().map(|s| s.0).collect();
        let Some((centre, radius, rms)) = fit_circle(&dense) else { continue };
        if rms > RING_RESIDUAL * radius || !(RING_MIN..=RING_MAX).contains(&radius) {
            continue;
        }
        let kind = order.iter().map(|&c| chains[c].kind).max_by_key(|k| k.rank()).unwrap_or(Kind::Unclassified);
        let tagged = order.iter().filter_map(|&c| chains[c].info.lanes.map(|l| l.0.max(l.1))).max();
        let lanes = tagged.unwrap_or(if radius >= 20.0 && kind.rank() >= 6 { 2 } else { 1 }).clamp(1, 4);
        let mut ways: Vec<i64> = order.iter().flat_map(|&c| chains[c].ways.clone()).collect();
        ways.sort_unstable();
        ways.dedup();
        let nodes: Vec<usize> = order.iter().map(|&c| chains[c].a).collect();
        let i = out.len();
        for &c in &order {
            chains[c].role = Role::Ring(i);
        }
        out.push((Ring { centre, radius, lanes, kind, node: usize::MAX, ways }, nodes));
    }
    out
}

/// How far out of a ring's centre the roads that ran onto it are cut (its outer kerb + 2 m).
fn ring_cut(r: &Ring) -> f64 {
    let width = r.lanes as f64 * if r.radius < 20.0 { 4.5 } else { 4.0 };
    r.radius + width * 0.5 + 2.0
}

// ---------------------------------------------------------------------------------------------
// Divided roads.

/// A divided road: its two carriageways' chains, `a` running along it, `b` against it (listed
/// in the order met going along `a`), and the axis down the middle.
#[derive(Clone, Debug, Default)]
struct Corridor {
    a: Vec<usize>,
    b: Vec<usize>,
    axis: Vec<V2>,
    /// (metres along the axis, distance between the carriageways there).
    gap: Vec<(f64, f64)>,
}

fn can_pair(c: &Chain) -> bool {
    c.role == Role::Plain && c.oneway && !c.link && !c.roundabout
}

/// How far apart two carriageways of a divided road of this kind may be: service roads and
/// tracks (unnamed) only a narrow island apart, else [`DIV_MAX`].
fn div_max(c: &Chain) -> f64 {
    if c.kind.class() >= 2 && c.info.name.is_empty() { 12.0 } else { DIV_MAX }
}

fn alike(x: &Chain, y: &Chain) -> bool {
    x.level() == y.level() && (x.kind == y.kind || (!x.info.name.is_empty() && x.info.name == y.info.name) || (!x.reference().is_empty() && x.reference() == y.reference()))
}

/// For every pair of chains that can be one divided road, how much of each has the other
/// beside it: (c, d) → metres of c with d across from it.
fn beside(chains: &[Chain], left_hand: bool) -> BTreeMap<(usize, usize), f64> {
    let cand: Vec<usize> = (0..chains.len()).filter(|&c| can_pair(&chains[c])).collect();
    let mut grid = geom::Grid::new(40.0);
    let mut segs: Vec<(usize, V2, V2)> = Vec::new();
    for &c in &cand {
        for w in chains[c].pts.windows(2) {
            grid.insert(segs.len(), Bbox::of(w));
            segs.push((c, w[0], w[1]));
        }
    }
    // every road, for what lies between two carriageways
    let mut all = geom::Grid::new(40.0);
    let mut all_segs: Vec<(usize, V2, V2)> = Vec::new();
    for (c, ch) in chains.iter().enumerate() {
        if ch.role == Role::Gone {
            continue;
        }
        for w in ch.pts.windows(2) {
            all.insert(all_segs.len(), Bbox::of(w));
            all_segs.push((c, w[0], w[1]));
        }
    }
    let cos_a = DIV_ANGLE.to_radians().cos();
    let mut out: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for &c in &cand {
        let (smp, w) = mid_samples(&chains[c].pts, STEP);
        for (p, t) in smp {
            let mut best: Option<(f64, usize, V2)> = None;
            for si in grid.query(Bbox::of(&[p]).grow(DIV_MAX)) {
                let (d, a, b) = segs[si];
                if d == c || !alike(&chains[c], &chains[d]) {
                    continue;
                }
                let q = geom::closest_on_segment(p, a, b);
                let v = q - p;
                let dist = v.length();
                if !(PAIR_MIN..=div_max(&chains[c]).min(div_max(&chains[d]))).contains(&dist) {
                    continue;
                }
                let td = (b - a).normalize_or(V2::Y);
                if t.dot(td) > -cos_a || (v / dist).dot(t).abs() > 0.5 {
                    continue;
                }
                // (the other carriageway on the left where traffic keeps right)
                let left = t.perp_dot(v) > 0.0;
                if left == left_hand {
                    continue;
                }
                if best.is_none_or(|(bd, bc, _)| dist < bd || (dist == bd && d < bc)) {
                    best = Some((dist, d, q));
                }
            }
            // (another road running along between them: two roads beside a third, not one
            // divided road)
            let between = |d: usize, q: V2| {
                all.query(Bbox::of(&[p, q])).into_iter().any(|si| {
                    let (e, a, b) = all_segs[si];
                    e != c && e != d && (b - a).normalize_or(V2::Y).dot(t).abs() > 0.85 && geom::seg_cross(p, q, a, b).is_some()
                })
            };
            if let Some((_, d, _)) = best.filter(|&(_, d, q)| !between(d, q)) {
                *out.entry((c, d)).or_default() += w;
            }
        }
    }
    out
}

/// A chain split at `s` metres along it: it keeps the first part, the second is returned
/// (a new node between them).
fn split_chain(chains: &mut Vec<Chain>, c: usize, s: f64, uf: &mut Uf, pos: &mut Vec<V2>) -> usize {
    // (not within half a metre of an end: then it stays whole)
    if !(s > 0.5 && s < chains[c].len - 0.5) {
        return c;
    }
    let n = uf.add();
    let at = geom::point_at(&chains[c].pts, s).0;
    pos.push(at);
    let mut second = chains[c].clone();
    second.pts = geom::sub(&chains[c].pts, s, f64::INFINITY);
    second.len = geom::length(&second.pts);
    second.a = n;
    chains[c].pts = geom::sub(&chains[c].pts, 0.0, s);
    chains[c].len = geom::length(&chains[c].pts);
    chains[c].b = n;
    chains.push(second);
    chains.len() - 1
}

/// A side's chains in order along it: (`a` side as they run; `b` side reversed).
fn side_line(chains: &[Chain], list: &[usize], reversed: bool) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::new();
    for &c in list {
        let p = &chains[c].pts;
        let it: Box<dyn Iterator<Item = &V2>> = if reversed { Box::new(p.iter().rev()) } else { Box::new(p.iter()) };
        for q in it {
            if out.last().is_none_or(|l: &V2| (*l - *q).length() > 1e-6) {
                out.push(*q);
            }
        }
    }
    out
}

/// One side's chains in order: those joined end to start, from one without a predecessor.
fn sequences(chains: &[Chain], side: &[usize]) -> Vec<Vec<usize>> {
    let mut by_start: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let ends: BTreeSet<usize> = side.iter().map(|&c| chains[c].b).collect();
    for &c in side {
        by_start.entry(chains[c].a).or_default().push(c);
    }
    let mut used: BTreeSet<usize> = BTreeSet::new();
    let mut out = Vec::new();
    let mut starts: Vec<usize> = side.iter().copied().filter(|&c| !ends.contains(&chains[c].a)).collect();
    starts.extend(side.iter().copied());
    for s in starts {
        if used.contains(&s) {
            continue;
        }
        let mut seq = vec![s];
        used.insert(s);
        loop {
            let c = *seq.last().unwrap_or(&s);
            let head = geom::end_heading(&chains[c].pts, true, 15.0);
            let next = by_start.get(&chains[c].b).into_iter().flatten().copied().filter(|n| !used.contains(n)).min_by(|x, y| {
                let tx = geom::turn(head, geom::norm_deg(geom::end_heading(&chains[*x].pts, false, 15.0) + 180.0)).abs();
                let ty = geom::turn(head, geom::norm_deg(geom::end_heading(&chains[*y].pts, false, 15.0) + 180.0)).abs();
                tx.total_cmp(&ty).then(x.cmp(y))
            });
            match next {
                Some(n) => {
                    used.insert(n);
                    seq.push(n);
                }
                None => break,
            }
        }
        out.push(seq);
    }
    out
}

/// The divided roads: pairs of one-way chains running opposite side by side (see the
/// contract), each pair of carriageway sequences trimmed so they end across from each
/// other, with the axis down the middle.
fn find_corridors(chains: &mut Vec<Chain>, uf: &mut Uf, pos: &mut Vec<V2>, left_hand: bool) -> Vec<Corridor> {
    let m = beside(chains, left_hand);
    let get = |c: usize, d: usize| m.get(&(c, d)).copied().unwrap_or(0.0);
    let mut puf = Uf::default();
    for _ in 0..chains.len() {
        puf.add();
    }
    let mut pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
    for &(c, d) in m.keys() {
        if c > d && m.contains_key(&(d, c)) {
            continue;
        }
        let short = chains[c].len.min(chains[d].len);
        let (x, y) = (get(c, d), get(d, c));
        if x >= 0.5 * short && y >= 0.5 * short && x + y >= 2.0 * DIV_SHARE * short {
            pairs.insert((c.min(d), c.max(d)));
            puf.union(c, d);
        }
    }
    let mut comps: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(c, d) in &pairs {
        let r = puf.find(c);
        let v = comps.entry(r).or_default();
        v.push(c);
        v.push(d);
    }
    let mut out: Vec<Corridor> = Vec::new();
    for comp in comps.values_mut() {
        comp.sort_unstable();
        comp.dedup();
        // two sides: chains paired are on opposite sides
        let mut side: BTreeMap<usize, bool> = BTreeMap::new();
        side.insert(comp[0], false);
        let mut stack = vec![comp[0]];
        let mut ok = true;
        while let Some(c) = stack.pop() {
            for &(x, y) in pairs.iter().filter(|(x, y)| *x == c || *y == c) {
                let o = if x == c { y } else { x };
                let want = !side[&c];
                match side.get(&o) {
                    Some(&s) if s != want => ok = false,
                    Some(_) => {}
                    None => {
                        side.insert(o, want);
                        stack.push(o);
                    }
                }
            }
        }
        if !ok {
            continue;
        }
        let sa: Vec<usize> = comp.iter().copied().filter(|c| !side[c]).collect();
        let sb: Vec<usize> = comp.iter().copied().filter(|c| side[c]).collect();
        let mut qa = sequences(chains, &sa);
        let mut qb = sequences(chains, &sb);
        // the best matched sequences paired first
        loop {
            let mut best: Option<(f64, usize, usize)> = None;
            for (i, x) in qa.iter().enumerate() {
                for (j, y) in qb.iter().enumerate() {
                    let s: f64 = x.iter().flat_map(|&c| y.iter().map(move |&d| (c, d))).map(|(c, d)| get(c, d) + get(d, c)).sum();
                    if s > 0.0 && best.is_none_or(|b| s > b.0) {
                        best = Some((s, i, j));
                    }
                }
            }
            let Some((_, i, j)) = best else { break };
            let a = qa.remove(i);
            let mut b = qb.remove(j);
            b.reverse();
            if let Some(c) = corridor(chains, a, b, uf, pos, out.len()) {
                out.push(c);
            }
        }
    }
    out
}

/// One divided road from its carriageways' chains (`a` along, `b` against, in `a`'s order):
/// the ends trimmed until they end across from each other, the axis made. None when too
/// little is left.
fn corridor(chains: &mut Vec<Chain>, mut a: Vec<usize>, mut b: Vec<usize>, uf: &mut Uf, pos: &mut Vec<V2>, index: usize) -> Option<Corridor> {
    for _ in 0..64 {
        if a.is_empty() || b.is_empty() {
            return None;
        }
        let la = side_line(chains, &a, false);
        let lb = side_line(chains, &b, true);
        let gap = (la[0] - lb[0]).length().min((la[la.len() - 1] - lb[lb.len() - 1]).length());
        let tol = 10.0 + gap.min(DIV_MAX);
        let (len_a, len_b) = (geom::length(&la), geom::length(&lb));
        // start: which one begins earlier, by how much
        let over_a = closest(&la, lb[0]).1;
        let over_b = closest(&lb, la[0]).1;
        if over_a > tol {
            let c = a[0];
            if over_a >= chains[c].len - tol * 0.5 {
                a.remove(0);
            } else {
                let rest = split_chain(chains, c, over_a, uf, pos);
                a[0] = rest;
            }
            continue;
        }
        if over_b > tol {
            let c = b[0];
            let l = chains[c].len;
            if over_b >= l - tol * 0.5 {
                b.remove(0);
            } else {
                // (the overhang is the chain's last part: it is split off, the first stays)
                let _ = split_chain(chains, c, l - over_b, uf, pos);
            }
            continue;
        }
        let end_a = len_a - closest(&la, lb[lb.len() - 1]).1;
        let end_b = len_b - closest(&lb, la[la.len() - 1]).1;
        if end_a > tol {
            let c = a[a.len() - 1];
            let l = chains[c].len;
            if end_a >= l - tol * 0.5 {
                a.pop();
            } else {
                let _ = split_chain(chains, c, l - end_a, uf, pos);
            }
            continue;
        }
        if end_b > tol {
            let c = b[b.len() - 1];
            if end_b >= chains[c].len - tol * 0.5 {
                b.pop();
            } else {
                let rest = split_chain(chains, c, end_b, uf, pos);
                let k = b.len() - 1;
                b[k] = rest;
            }
            continue;
        }
        // the axis: down the middle
        let (axis, gap) = midline(&la, &lb);
        let (la_len, lb_len) = (len_a, len_b);
        if la_len < 15.0 || lb_len < 15.0 || la_len > 2.5 * lb_len || lb_len > 2.5 * la_len || axis.len() < 2 {
            return None;
        }
        // (still side by side over most of it)
        let near = gap.iter().filter(|(_, d)| (PAIR_MIN * 0.5..=DIV_MAX * 1.25).contains(d)).count();
        if (near as f64) < 0.5 * gap.len() as f64 {
            return None;
        }
        // (a car park's lanes are no divided road: service roads only when long)
        if chains[a[0]].kind.class() >= 2 && geom::length(&axis) < 80.0 {
            return None;
        }
        // (two sides of a block driven round one way are farther apart than they are long)
        let mut ds: Vec<f64> = gap.iter().map(|g| g.1).collect();
        ds.sort_by(f64::total_cmp);
        if ds[ds.len() / 2] > 25.0 && geom::length(&axis) < 1.5 * ds[ds.len() / 2] {
            return None;
        }
        for &c in a.iter().chain(b.iter()) {
            chains[c].role = Role::Side(index);
        }
        return Some(Corridor { a, b, axis, gap });
    }
    None
}

/// The middle line between two lines running the same way, and the distance between them
/// along it: (axis, [(metres along the axis, distance)]).
fn midline(a: &[V2], b: &[V2]) -> (Vec<V2>, Vec<(f64, f64)>) {
    let mut pts: Vec<(V2, f64)> = Vec::new();
    for (p, _, _) in samples(a, 2.0) {
        let (q, _, d) = closest(b, p);
        pts.push(((p + q) * 0.5, d));
    }
    // ends: halfway between the lines' ends
    let (s, e) = ((a[0] + b[0]) * 0.5, (a[a.len() - 1] + b[b.len() - 1]) * 0.5);
    let dir = (e - s).normalize_or(V2::Y);
    let mut axis = vec![s];
    let mut dist = vec![(a[0] - b[0]).length()];
    for (p, d) in pts {
        // (going on: never back on itself)
        let last = axis[axis.len() - 1];
        let ahead = (p - last).dot(dir) > 0.5 && (e - p).dot(dir) > 0.5;
        let forward = (p - last).dot(geom::point_at(a, closest(a, p).1).1) > 0.5;
        if ahead && forward {
            axis.push(p);
            dist.push(d);
        }
    }
    axis.push(e);
    dist.push((a[a.len() - 1] - b[b.len() - 1]).length());
    let mut gap = Vec::new();
    let mut s = 0.0;
    for i in 0..axis.len() {
        if i > 0 {
            s += (axis[i] - axis[i - 1]).length();
        }
        gap.push((s, dist[i]));
    }
    let simple = simplify(&axis, 0.15);
    (simple, gap)
}

// ---------------------------------------------------------------------------------------------
// Streets in the making.

#[derive(Clone, Debug)]
struct Draft {
    from: usize,
    to: usize,
    axis: Vec<V2>,
    kind: Kind,
    link: bool,
    oneway: bool,
    divided: Option<f64>,
    ring: Option<usize>,
    layer: i8,
    bridge: bool,
    tunnel: bool,
    info: Info,
    ways: Vec<i64>,
}

impl Draft {
    fn of_chain(c: &Chain) -> Draft {
        Draft {
            from: c.a,
            to: c.b,
            axis: c.pts.clone(),
            kind: c.kind,
            link: c.link,
            oneway: c.oneway,
            divided: None,
            ring: match c.role {
                Role::Ring(i) => Some(i),
                _ => None,
            },
            layer: c.layer,
            bridge: c.bridge,
            tunnel: c.tunnel,
            info: c.info.clone(),
            ways: c.ways.clone(),
        }
    }

    fn len(&self) -> f64 {
        geom::length(&self.axis)
    }

    fn reversed(&self) -> Draft {
        let mut d = self.clone();
        std::mem::swap(&mut d.from, &mut d.to);
        d.axis.reverse();
        d.info = d.info.reversed();
        d
    }

    fn level(&self) -> (i8, bool, bool) {
        (self.layer, self.bridge, self.tunnel)
    }

    /// Half the width of its roadway (both carriageways and the median of a divided one).
    fn half_band(&self) -> f64 {
        let half = half_roadway(self.kind, self.oneway || self.divided.is_some(), self.info.lanes, if self.divided.is_some() { None } else { self.info.width });
        match self.divided {
            Some(d) => d * 0.5 + half,
            None => half,
        }
    }
}

/// Half a roadway's width, as well as can be told before cross-sections are made: for a
/// divided street one carriageway's.
fn half_roadway(kind: Kind, one_carriageway_oneway: bool, lanes: Option<(u8, u8)>, width: Option<f64>) -> f64 {
    if let Some(w) = width {
        return w * 0.5;
    }
    let lane = match kind.class() {
        0 => 3.5,
        1 => 3.25,
        _ => 3.0,
    };
    let usual = match kind {
        Kind::Motorway => 3,
        Kind::Trunk | Kind::Primary => 2,
        _ => 1,
    };
    let n = match (lanes, one_carriageway_oneway) {
        (Some((f, _)), true) => f.max(1) as f64,
        (Some((f, b)), false) => (f + b).max(2) as f64,
        (None, true) => usual as f64,
        (None, false) => 2.0 * usual as f64,
    };
    (n * lane * 0.5).max(2.0)
}

/// The divided street pieces of a corridor: cut at each place a cross street (or anything
/// else) meets either carriageway; the nodes on its two carriageways that are one place
/// made one node. Median pieces of cross streets and U-turn connectors are dropped.
fn corridor_drafts(cor: &Corridor, chains: &mut [Chain], uf: &mut Uf, pos: &[V2], placed: &mut Vec<(usize, V2)>) -> Vec<Draft> {
    let axis = &cor.axis;
    let total = geom::length(axis);
    let median_gap = {
        let mut v: Vec<f64> = cor.gap.iter().map(|g| g.1).collect();
        v.sort_by(f64::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(10.0)
    };
    // the nodes along each side, in order
    let mut a_nodes = vec![chains[cor.a[0]].a];
    a_nodes.extend(cor.a.iter().map(|&c| chains[c].b));
    let mut b_nodes = vec![chains[cor.b[0]].b];
    b_nodes.extend(cor.b.iter().map(|&c| chains[c].a));
    let on_a: BTreeSet<usize> = a_nodes.iter().copied().collect();
    let on_b: BTreeSet<usize> = b_nodes.iter().copied().collect();
    let mine: BTreeSet<usize> = cor.a.iter().chain(cor.b.iter()).copied().collect();
    // connectors across the median: dropped, their ends one place
    let mut local = Uf::default();
    let mut lid: BTreeMap<usize, usize> = BTreeMap::new();
    for &n in a_nodes.iter().chain(b_nodes.iter()) {
        lid.entry(n).or_insert_with(|| local.add());
    }
    for c in 0..chains.len() {
        let ch = &chains[c];
        if ch.role != Role::Plain {
            continue;
        }
        let across = (on_a.contains(&ch.a) && on_b.contains(&ch.b)) || (on_b.contains(&ch.a) && on_a.contains(&ch.b));
        if across && ch.len <= 1.5 * median_gap + 15.0 {
            let (x, y) = (lid[&ch.a], lid[&ch.b]);
            chains[c].role = Role::Gone;
            local.union(x, y);
        }
    }
    // the places: groups of nodes, each at a distance along the axis
    let start_nodes = [a_nodes[0], b_nodes[0]];
    let end_nodes = [a_nodes[a_nodes.len() - 1], b_nodes[b_nodes.len() - 1]];
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (&n, &l) in &lid {
        groups.entry(local.find(l)).or_default().push(n);
    }
    let mut places: Vec<(f64, Vec<usize>)> = Vec::new();
    for members in groups.values() {
        let u = if members.iter().any(|n| start_nodes.contains(n)) {
            0.0
        } else if members.iter().any(|n| end_nodes.contains(n)) {
            total
        } else {
            members.iter().map(|&n| closest(axis, pos[n]).1).sum::<f64>() / members.len() as f64
        };
        places.push((u, members.clone()));
    }
    places.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    // places closer than CLUSTER along the axis are one (the ends stay the ends)
    let mut merged: Vec<(f64, Vec<usize>)> = Vec::new();
    for (u, m) in places {
        let u = if u < CLUSTER && u > 0.0 { 0.0 } else if u > total - CLUSTER && u < total { total } else { u };
        match merged.last_mut() {
            Some(last) if u - last.0 < CLUSTER && !(last.0 == 0.0 && u == total) => {
                let n = last.1.len() as f64;
                if last.0 != 0.0 && u != total {
                    last.0 = (last.0 * n + u * m.len() as f64) / (n + m.len() as f64);
                } else if u == total {
                    last.0 = total;
                }
                last.1.extend(m);
            }
            _ => merged.push((u, m)),
        }
    }
    // a place is a cut where anything else meets the carriageways there, or they change
    let mut touching: BTreeMap<usize, usize> = BTreeMap::new();
    for (c, ch) in chains.iter().enumerate() {
        if mine.contains(&c) || ch.role == Role::Gone {
            continue;
        }
        *touching.entry(ch.a).or_default() += 1;
        *touching.entry(ch.b).or_default() += 1;
    }
    let change = |n: usize, side: &[usize], chains: &[Chain]| -> bool {
        let x = side.iter().find(|&&c| chains[c].b == n || chains[c].a == n);
        let y = side.iter().rev().find(|&&c| chains[c].b == n || chains[c].a == n);
        match (x, y) {
            (Some(&x), Some(&y)) if x != y => (chains[x].kind, chains[x].level()) != (chains[y].kind, chains[y].level()),
            _ => false,
        }
    };
    let last = merged.len().saturating_sub(1);
    let cuts: Vec<(f64, Vec<usize>)> = merged
        .into_iter()
        .enumerate()
        .filter(|(i, (_, m))| *i == 0 || *i == last || m.iter().any(|n| touching.contains_key(n) || change(*n, &cor.a, chains) || change(*n, &cor.b, chains)))
        .map(|(_, p)| p)
        .collect();
    if cuts.len() < 2 {
        return Vec::new();
    }
    // the places become nodes
    let mut at_cut: Vec<usize> = Vec::new();
    for (u, m) in &cuts {
        for w in m.windows(2) {
            uf.union(w[0], w[1]);
        }
        let p = geom::point_at(axis, *u).0;
        placed.push((m[0], p));
        at_cut.push(m[0]);
    }
    // which side's carriageway lies right of the axis
    let mid_a = geom::point_at(&side_line(chains, &cor.a, false), 0.5 * geom::length(&side_line(chains, &cor.a, false))).0;
    let a_right = geom::project(axis, mid_a).1 > 0.0;
    // a chain's stretch along the axis
    let span = |c: usize| -> (f64, f64) {
        let (x, y) = (closest(axis, chains[c].pts[0]).1, closest(axis, chains[c].pts[chains[c].pts.len() - 1]).1);
        (x.min(y), x.max(y))
    };
    let mut out = Vec::new();
    for i in 0..cuts.len() - 1 {
        let (u0, u1) = (cuts[i].0, cuts[i + 1].0);
        if u1 - u0 < 0.5 {
            continue;
        }
        let best = |side: &[usize]| -> usize {
            *side
                .iter()
                .max_by(|&&x, &&y| {
                    let o = |c: usize| {
                        let (s0, s1) = span(c);
                        (s1.min(u1) - s0.max(u0)).max(0.0)
                    };
                    o(x).total_cmp(&o(y)).then(y.cmp(&x))
                })
                .unwrap_or(&side[0])
        };
        let (ca, cb) = (best(&cor.a), best(&cor.b));
        let mut ds: Vec<f64> = cor.gap.iter().filter(|g| g.0 >= u0 && g.0 <= u1).map(|g| g.1).collect();
        ds.sort_by(f64::total_cmp);
        let d = ds.get(ds.len() / 2).copied().unwrap_or(median_gap).max(1.0);
        let (ia, ib) = (&chains[ca].info, &chains[cb].info);
        let mut info = ia.clone();
        info.lanes = match (ia.lanes, ib.lanes) {
            (None, None) => None,
            (x, y) => Some((x.or(y).map(|l| l.0).unwrap_or(1), y.or(x).map(|l| l.0).unwrap_or(1))),
        };
        // (each carriageway's outer side)
        info.sidewalk = if a_right { [ib.sidewalk[1], ia.sidewalk[1]] } else { [ia.sidewalk[0], ib.sidewalk[0]] };
        if info.name.is_empty() {
            info.name = ib.name.clone();
        }
        let mut ways: Vec<i64> = Vec::new();
        for &c in cor.a.iter().chain(cor.b.iter()) {
            let (s0, s1) = span(c);
            if s1.min(u1) - s0.max(u0) > 0.0 || c == ca || c == cb {
                for w in &chains[c].ways {
                    if !ways.contains(w) {
                        ways.push(*w);
                    }
                }
            }
        }
        let ch = &chains[ca];
        out.push(Draft {
            from: at_cut[i],
            to: at_cut[i + 1],
            axis: geom::sub(axis, u0, u1),
            kind: ch.kind,
            link: false,
            oneway: false,
            // (closer than a median: one two-way road drawn as two ways)
            divided: (d >= DIV_MIN).then_some(d),
            ring: None,
            layer: ch.layer,
            bridge: ch.bridge,
            tunnel: ch.tunnel,
            info,
            ways,
        });
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The streets.

/// The streets of a graph: see `docs/roadnet.md`, stage B.
pub fn build(g: &Graph, input: &Input) -> StreetNet {
    let mut notes: Vec<String> = Vec::new();
    let mut chains = chains(g);
    // the nodes: the graph's, and those made here; which are one place
    let mut uf = Uf::default();
    let mut pos: Vec<V2> = Vec::with_capacity(g.nodes.len());
    for n in &g.nodes {
        uf.add();
        pos.push(n.at);
    }
    let n_graph = g.nodes.len();

    // roundabouts
    let found = find_rings(&mut chains);
    let mut rings: Vec<Ring> = Vec::new();
    let mut ring_rep: Vec<usize> = Vec::new();
    for (r, nodes) in found {
        for w in nodes.windows(2) {
            uf.union(w[0], w[1]);
        }
        ring_rep.push(nodes[0]);
        rings.push(r);
    }

    // divided roads
    let left_hand = input.left_hand || input.region == crate::input::Region::British;
    let cors = find_corridors(&mut chains, &mut uf, &mut pos, left_hand);
    let mut placed: Vec<(usize, V2)> = Vec::new();
    let mut drafts: Vec<Draft> = Vec::new();
    for c in &cors {
        let d = corridor_drafts(c, &mut chains, &mut uf, &pos, &mut placed);
        if d.is_empty() {
            // (nothing to cut it at: its carriageways stay one-way streets)
            for &ch in c.a.iter().chain(c.b.iter()) {
                chains[ch].role = Role::Plain;
            }
        }
        drafts.extend(d);
    }
    for c in &chains {
        if matches!(c.role, Role::Plain | Role::Ring(_)) {
            drafts.push(Draft::of_chain(c));
        }
    }

    // where each place is
    let mut class_pos: BTreeMap<usize, (V2, usize)> = BTreeMap::new();
    for &(n, p) in &placed {
        let r = uf.find(n);
        let e = class_pos.entry(r).or_insert((V2::ZERO, 0));
        e.0 += p;
        e.1 += 1;
    }
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for n in 0..pos.len() {
        let r = uf.find(n);
        members.entry(r).or_default().push(n);
    }
    let mut at: BTreeMap<usize, V2> = BTreeMap::new();
    for (r, m) in &members {
        let p = match class_pos.get(r) {
            Some((s, k)) => *s / *k as f64,
            None => m.iter().map(|&n| pos[n]).sum::<V2>() / m.len() as f64,
        };
        at.insert(*r, p);
    }
    let ring_class = |uf: &mut Uf| -> BTreeMap<usize, usize> { ring_rep.iter().enumerate().map(|(i, &n)| (uf.find(n), i)).collect() };
    for (i, &n) in ring_rep.iter().enumerate() {
        let r = uf.find(n);
        at.insert(r, rings[i].centre);
    }

    // places close round a ring, joined to it by a street, are part of the ring's junction
    loop {
        let rc = ring_class(&mut uf);
        let mut joined = false;
        for d in &drafts {
            if d.ring.is_some() {
                continue;
            }
            let (f, t) = (uf.find(d.from), uf.find(d.to));
            for (x, y) in [(f, t), (t, f)] {
                let Some(&i) = rc.get(&x) else { continue };
                if rc.contains_key(&y) || members.get(&y).is_some_and(|m| m.iter().any(|&n| n < n_graph && g.nodes[n].map_edge)) {
                    continue;
                }
                let py = at.get(&y).copied().unwrap_or(pos[y]);
                if (py - rings[i].centre).length() < ring_cut(&rings[i]) + 1.0 {
                    uf.union(x, y);
                    joined = true;
                }
            }
            if joined {
                break;
            }
        }
        if !joined {
            break;
        }
        // (the ring's class may have a new root)
        for (i, &n) in ring_rep.iter().enumerate() {
            let r = uf.find(n);
            at.insert(r, rings[i].centre);
        }
    }
    let rc = ring_class(&mut uf);
    let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for n in 0..pos.len() {
        let r = uf.find(n);
        members.entry(r).or_default().push(n);
    }
    for d in &mut drafts {
        d.from = uf.find(d.from);
        d.to = uf.find(d.to);
        if let Some(i) = d.ring {
            let r = uf.find(ring_rep[i]);
            d.from = r;
            d.to = r;
        }
    }
    // streets from a ring back to it (within its junction) dropped
    drafts.retain(|d| d.ring.is_some() || !(d.from == d.to && rc.contains_key(&d.from)) || {
        let i = rc[&d.from];
        let far = d.axis.iter().map(|p| (*p - rings[i].centre).length()).fold(0.0, f64::max);
        far > ring_cut(&rings[i]) + 30.0
    });
    let pos_of = |n: usize, at: &BTreeMap<usize, V2>| at.get(&n).copied().unwrap_or_else(|| pos.get(n).copied().unwrap_or(V2::ZERO));
    // two one-way streets between the same two places, opposite: one street
    let map_edge_class: BTreeSet<usize> = members.iter().filter(|(_, m)| m.iter().any(|&n| n < n_graph && g.nodes[n].map_edge)).map(|(r, _)| *r).collect();
    join_edge_ends(&mut drafts, &map_edge_class, &mut at, &mut members, &pos);
    pair_opposite(&mut drafts);

    // ends brought to their places (not yet onto rings: cut below)
    for d in drafts.iter_mut().filter(|d| d.ring.is_none()) {
        if !rc.contains_key(&d.from) {
            bring_start(&mut d.axis, pos_of(d.from, &at));
        }
        if !rc.contains_key(&d.to) {
            bring_end(&mut d.axis, pos_of(d.to, &at));
        }
    }


    // the roads onto a ring: cut at its outer edge, straight on to the centre
    for d in drafts.iter_mut().filter(|d| d.ring.is_none()) {
        for at_end in [false, true] {
            let n = if at_end { d.to } else { d.from };
            let Some(&i) = rc.get(&n) else { continue };
            if at_end {
                d.axis.reverse();
            }
            let ok = cut_onto_ring(&mut d.axis, rings[i].centre, ring_cut(&rings[i]));
            if at_end {
                d.axis.reverse();
            }
            if !ok {
                d.axis.clear();
            }
        }
    }
    drafts.retain(|d| d.axis.len() >= 2);

    // drops
    let mut next_node = pos.len();
    for _ in 0..3 {
        let before = drafts.len();
        // (a street from a place back to itself staying near it: inside its junction)
        drafts.retain(|d| {
            d.ring.is_some() || d.from != d.to || {
                let c = pos_of(d.from, &at);
                d.axis.iter().map(|p| (*p - c).length()).fold(0.0, f64::max) >= 40.0
            }
        });
        drop_service_alongside(&mut drafts);
        drop_stubs(&mut drafts, &map_edge_class, &rc);
        drop_isolated_service(&mut drafts);
        rejoin(&mut drafts, &map_edge_class, &rc);
        if drafts.len() == before {
            break;
        }
    }
    // a street from a place back to itself: dropped when it stays near, else split in two
    let mut extra: Vec<(usize, V2)> = Vec::new();
    let mut k = 0;
    while k < drafts.len() {
        let d = &drafts[k];
        if d.ring.is_none() && d.from == d.to {
            let c = pos_of(d.from, &at);
            let far = d.axis.iter().map(|p| (*p - c).length()).fold(0.0, f64::max);
            if far < 40.0 {
                drafts.remove(k);
                continue;
            }
            let half = d.len() * 0.5;
            let mut second = d.clone();
            let n = next_node;
            next_node += 1;
            let mid = geom::point_at(&d.axis, half).0;
            extra.push((n, mid));
            second.axis = geom::sub(&d.axis, half, f64::INFINITY);
            second.from = n;
            let first_axis = geom::sub(&d.axis, 0.0, half);
            drafts[k].axis = first_axis;
            drafts[k].to = n;
            drafts.push(second);
        }
        k += 1;
    }
    for (n, p) in extra {
        at.insert(n, p);
    }
    // streets running on each other: made one, or their common stretch made one
    // (their ends where their nodes are, as laid)
    for d in drafts.iter_mut().filter(|d| d.ring.is_none() && d.axis.len() >= 2) {
        d.axis[0] = pos_of(d.from, &at);
        let k = d.axis.len() - 1;
        d.axis[k] = pos_of(d.to, &at);
    }
    // (rejoining what untangling left at agreeing nodes can bring two together again)
    for _ in 0..3 {
        untangle(&mut drafts, &mut at, &pos, &mut next_node, &rc);
        let before = drafts.len();
        rejoin(&mut drafts, &map_edge_class, &rc);
        if drafts.len() == before {
            break;
        }
    }

    // the street nodes, in order of first use
    let mut index: BTreeMap<usize, usize> = BTreeMap::new();
    let mut nodes: Vec<SNode> = Vec::new();
    let mut order: Vec<usize> = Vec::new();
    for d in &drafts {
        for n in [d.from, d.to] {
            if !index.contains_key(&n) {
                index.insert(n, nodes.len());
                order.push(n);
                let graph: Vec<usize> = members.get(&n).map(|m| m.iter().copied().filter(|&x| x < n_graph).collect()).unwrap_or_default();
                let mut s = SNode { at: pos_of(n, &at), graph, ..Default::default() };
                for &x in &s.graph.clone() {
                    let gn = &g.nodes[x];
                    s.signals |= gn.signals;
                    s.crossing |= gn.crossing;
                    s.mini_roundabout |= gn.mini_roundabout;
                    s.map_edge |= gn.map_edge;
                }
                nodes.push(s);
            }
        }
    }
    for (i, &n) in ring_rep.iter().enumerate() {
        let r = uf.find(n);
        match index.get(&r) {
            Some(&k) => rings[i].node = k,
            None => {
                index.insert(r, nodes.len());
                let graph: Vec<usize> = members.get(&r).map(|m| m.iter().copied().filter(|&x| x < n_graph).collect()).unwrap_or_default();
                nodes.push(SNode { at: rings[i].centre, graph, ..Default::default() });
                rings[i].node = nodes.len() - 1;
            }
        }
    }
    let clip = input.clip;
    let clipped = clip.min.x <= clip.max.x && clip.min.y <= clip.max.y;
    let mut streets: Vec<Street> = Vec::with_capacity(drafts.len());
    for d in drafts {
        let (from, to) = (index[&d.from], index[&d.to]);
        let mut axis = d.axis;
        if axis.len() < 2 {
            axis = vec![nodes[from].at, nodes[to].at];
        }
        if d.ring.is_none() {
            axis[0] = nodes[from].at;
            let k = axis.len() - 1;
            axis[k] = nodes[to].at;
        }
        if clipped {
            for p in &mut axis {
                *p = p.clamp(clip.min, clip.max);
            }
        }
        axis.dedup_by(|a, b| (*a - *b).length() < 1e-6);
        if axis.len() < 2 {
            axis = vec![nodes[from].at, nodes[to].at];
        }
        streets.push(Street {
            from,
            to,
            axis,
            kind: d.kind,
            link: d.link,
            oneway: d.oneway,
            divided: d.divided,
            lanes: d.info.lanes,
            width: d.info.width,
            sidewalk: d.info.sidewalk,
            ring: d.ring,
            layer: d.layer,
            bridge: d.bridge,
            tunnel: d.tunnel,
            lit: d.info.lit,
            surface: d.info.surface,
            maxspeed: d.info.maxspeed,
            name: d.info.name,
            ways: d.ways,
            tags: d.info.tags,
        });
    }
    let mut net = StreetNet { nodes, streets, rings, merges: Vec::new(), paths: Vec::new(), notes: Vec::new() };
    net.merges = merges(&net);
    let (paths, absorbed) = paths(g, &mut net);
    net.paths = paths;
    let divided = net.streets.iter().filter(|s| s.divided.is_some()).count();
    notes.push(format!("streets: {} ({} divided), {} rings, {} merges, {} paths, {} footways taken as sidewalks", net.streets.len(), divided, net.rings.len(), net.merges.len(), net.paths.len(), absorbed));
    net.notes = notes;
    net
}

/// A road onto a ring, given from its ring end: cut where it is `cut` out from the centre,
/// and run straight on to the centre from there. False when it never gets out that far.
fn cut_onto_ring(axis: &mut Vec<V2>, centre: V2, cut: f64) -> bool {
    for i in 0..axis.len().saturating_sub(1) {
        let (a, b) = (axis[i], axis[i + 1]);
        if (b - centre).length() < cut {
            continue;
        }
        // where along a–b it crosses the circle (the outer root)
        let (d, f) = (b - a, a - centre);
        let (qa, qb, qc) = (d.dot(d), 2.0 * f.dot(d), f.dot(f) - cut * cut);
        let t = if qa > 1e-12 { ((-qb + (qb * qb - 4.0 * qa * qc).max(0.0).sqrt()) / (2.0 * qa)).clamp(0.0, 1.0) } else { 1.0 };
        let x = a.lerp(b, t);
        let mut out = vec![centre, x];
        out.extend(axis[i + 1..].iter().copied());
        out.dedup_by(|p, q| (*p - *q).length() < 1e-6);
        *axis = out;
        return axis.len() >= 2;
    }
    false
}

/// A divided road's two carriageways running off the map too short to be paired: two
/// opposite one-way streets from one place to two ends on the map's edge close together.
/// Those ends are made one, halfway, so the two are paired as one street.
fn join_edge_ends(drafts: &mut [Draft], map_edge: &BTreeSet<usize>, at: &mut BTreeMap<usize, V2>, members: &mut BTreeMap<usize, Vec<usize>>, pos: &[V2]) {
    let place = |n: usize, at: &BTreeMap<usize, V2>| at.get(&n).copied().unwrap_or_else(|| pos.get(n).copied().unwrap_or(V2::ZERO));
    loop {
        let mut found: Option<(usize, usize)> = None;
        'search: for i in 0..drafts.len() {
            for j in i + 1..drafts.len() {
                let (x, y) = (&drafts[i], &drafts[j]);
                if !x.oneway || !y.oneway || x.ring.is_some() || y.ring.is_some() || x.level() != y.level() || x.link != y.link || x.len() > 80.0 || y.len() > 80.0 {
                    continue;
                }
                let ends = if x.from == y.to && x.to != y.from {
                    (x.to, y.from)
                } else if x.to == y.from && x.from != y.to {
                    (x.from, y.to)
                } else {
                    continue;
                };
                if map_edge.contains(&ends.0) && map_edge.contains(&ends.1) && (place(ends.0, at) - place(ends.1, at)).length() < DIV_MAX {
                    found = Some(ends);
                    break 'search;
                }
            }
        }
        let Some((p, q)) = found else { break };
        let (keep, gone) = (p.min(q), p.max(q));
        let mid = (place(p, at) + place(q, at)) * 0.5;
        at.insert(keep, mid);
        let moved = members.remove(&gone).unwrap_or_default();
        members.entry(keep).or_default().extend(moved);
        for d in drafts.iter_mut() {
            if d.from == gone || d.from == keep {
                d.from = keep;
                bring_start(&mut d.axis, mid);
            }
            if d.to == gone || d.to == keep {
                d.to = keep;
                bring_end(&mut d.axis, mid);
            }
        }
    }
}

/// Two one-way streets between the same two places running opposite (a road split round a
/// traffic island, a roundabout's entry and exit): one two-way street down their middle.
fn pair_opposite(drafts: &mut Vec<Draft>) {
    let mut i = 0;
    while i < drafts.len() {
        let mut found = None;
        if drafts[i].oneway && drafts[i].ring.is_none() && drafts[i].from != drafts[i].to {
            for j in i + 1..drafts.len() {
                let (x, y) = (&drafts[i], &drafts[j]);
                if y.oneway && y.ring.is_none() && y.from == x.to && y.to == x.from && x.level() == y.level() && x.link == y.link && x.len() < 250.0 && y.len() < 250.0 {
                    found = Some(j);
                    break;
                }
            }
        }
        let Some(j) = found else {
            i += 1;
            continue;
        };
        let y = drafts.remove(j);
        let x = &drafts[i];
        let back: Vec<V2> = y.axis.iter().rev().copied().collect();
        let (axis, gap) = midline(&x.axis, &back);
        let mean = gap.iter().map(|g| g.1).sum::<f64>() / gap.len().max(1) as f64;
        let far = gap.iter().map(|g| g.1).fold(0.0, f64::max);
        // (a block driven round one way is no road split round an island)
        if far > 30.0 || mean > 22.0 {
            // (too far apart to be one road)
            drafts.insert(j, y);
            i += 1;
            continue;
        }
        let x = &mut drafts[i];
        x.axis = axis;
        x.oneway = false;
        x.divided = (mean >= DIV_MIN).then_some(mean);
        if x.kind.rank() < y.kind.rank() {
            x.kind = y.kind;
        }
        let back_info = y.info.reversed();
        x.info.lanes = match (x.info.lanes, back_info.lanes) {
            (None, None) => None,
            (a, b) => Some((a.map(|l| l.0).or(b.map(|l| l.1)).unwrap_or(1), b.map(|l| l.1).or(a.map(|l| l.0)).unwrap_or(1))),
        };
        // (each one's outer side: the island between them)
        x.info.sidewalk = [back_info.sidewalk[0], x.info.sidewalk[1]];
        for w in y.ways {
            if !x.ways.contains(&w) {
                x.ways.push(w);
            }
        }
        i += 1;
    }
}

/// Pairs of streets (not rings, one level) whose axes run within [`CLOSE`] of each other
/// over more than [`CLOSE_LEN`]: (i, j, metres of i close to j), most first.
fn close_drafts(drafts: &[Draft]) -> Vec<(usize, usize, f64)> {
    let mut grid = geom::Grid::new(20.0);
    let mut segs: Vec<(usize, V2, V2)> = Vec::new();
    for (i, d) in drafts.iter().enumerate() {
        if d.ring.is_some() {
            continue;
        }
        for w in d.axis.windows(2) {
            grid.insert(segs.len(), Bbox::of(w));
            segs.push((i, w[0], w[1]));
        }
    }
    let mut close: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (i, d) in drafts.iter().enumerate() {
        if d.ring.is_some() {
            continue;
        }
        let (smp, w) = mid_samples(&d.axis, 1.0);
        for (p, _) in smp {
            let mut hit: Vec<usize> = Vec::new();
            for m in grid.query(Bbox::of(&[p]).grow(CLOSE)) {
                let (j, a, b) = segs[m];
                if j != i && !hit.contains(&j) && drafts[j].level() == d.level() && geom::dist_to_segment(p, a, b) < CLOSE {
                    hit.push(j);
                }
            }
            for j in hit {
                *close.entry((i, j)).or_default() += w;
            }
        }
    }
    let mut out: Vec<(usize, usize, f64)> = close.iter().filter(|(&(i, j), &l)| i < j && l.max(close.get(&(j, i)).copied().unwrap_or(0.0)) > CLOSE_LEN).map(|(&(i, j), &l)| (i, j, l.max(close.get(&(j, i)).copied().unwrap_or(0.0)))).collect();
    out.sort_by(|x, y| y.2.total_cmp(&x.2).then((x.0, x.1).cmp(&(y.0, y.1))));
    out
}

/// Which of two streets is the more important (kept when they are made one).
fn outranks(x: &Draft, y: &Draft) -> bool {
    let key = |d: &Draft| (d.kind.rank(), d.divided.is_some(), !d.link, !d.oneway, (d.len() * 10.0) as i64);
    key(x) >= key(y)
}

/// Two streets made one: the more important one's tags, both ways' OSM ways, two-way unless
/// both are one-way the same way. `y` is given running the same way as `x` where it can.
fn fuse(x: &Draft, y: &Draft, axis: Vec<V2>, same_way: bool) -> Draft {
    let (top, other) = if outranks(x, y) { (x, y) } else { (y, x) };
    let mut z = top.clone();
    if top.from != x.from {
        // (the kept one's tags seen along x)
        z = z.reversed();
    }
    z.from = x.from;
    z.to = x.to;
    z.axis = axis;
    z.oneway = x.oneway && y.oneway && same_way;
    if x.oneway && y.oneway && !same_way {
        // (the two directions: each one's lanes)
        let (a, b) = (x.info.lanes.map(|l| l.0), y.info.lanes.map(|l| l.0));
        z.info.lanes = match (a, b) {
            (None, None) => None,
            (a, b) => Some((a.or(b).unwrap_or(1), b.or(a).unwrap_or(1))),
        };
    }
    z.divided = top.divided;
    for w in &other.ways {
        if !z.ways.contains(w) {
            z.ways.push(*w);
        }
    }
    z
}

/// A street seen from node `n` (reversed when it ends there): its axis from `n`.
fn from_node(d: &Draft, n: usize) -> Vec<V2> {
    if d.from == n { d.axis.clone() } else { d.axis.iter().rev().copied().collect() }
}

/// A street split `s` metres from its end at node `n`, at the new node `m`: (the piece at
/// `n`, the rest), both as the street runs.
fn split_at(d: &Draft, n: usize, s: f64, m: usize) -> (Draft, Draft) {
    let len = d.len();
    let t = (if d.from == n { s } else { len - s }).clamp(len.min(0.25), (len - 0.25).max(len.min(0.25)));
    let (mut first, mut second) = (d.clone(), d.clone());
    let cut = geom::point_at(&d.axis, t).0;
    first.axis = geom::sub(&d.axis, 0.0, t);
    if first.axis.len() < 2 {
        first.axis = vec![d.axis[0], cut];
    }
    first.to = m;
    second.axis = geom::sub(&d.axis, t, f64::INFINITY);
    if second.axis.len() < 2 {
        second.axis = vec![cut, d.axis[d.axis.len() - 1]];
    }
    second.from = m;
    if d.from == n { (first, second) } else { (second, first) }
}

/// No two streets on one level run on each other (closer than [`CLOSE`] over more than
/// [`CLOSE_LEN`]): OSM's one corridor drawn as two ways.
/// * Between the same two places: made one street (two-way when they run opposite).
/// * Leaving (or reaching) one place together and parting: their common stretch is one street
///   from that place to a new node where they part (a fork), each going on from there; one
///   lying wholly along the other is that one's stretch.
fn untangle(drafts: &mut Vec<Draft>, at: &mut BTreeMap<usize, V2>, pos: &[V2], next_node: &mut usize, rc: &BTreeMap<usize, usize>) {
    let pos_of = |n: usize, at: &BTreeMap<usize, V2>| at.get(&n).copied().unwrap_or_else(|| pos.get(n).copied().unwrap_or(V2::ZERO));
    let mut skip: BTreeSet<(Vec<i64>, Vec<i64>)> = BTreeSet::new();
    for _ in 0..400 {
        let pairs = close_drafts(drafts);
        let found = pairs.into_iter().find(|&(i, j, _)| !skip.contains(&(drafts[i].ways.clone(), drafts[j].ways.clone())));
        let Some((i, j, _)) = found else { break };
        let (x, y) = (drafts[i].clone(), drafts[j].clone());
        // same two places
        if (x.from == y.from && x.to == y.to) || (x.from == y.to && x.to == y.from) {
            let same_way = x.from == y.from;
            let ya = if same_way { y.axis.clone() } else { y.axis.iter().rev().copied().collect() };
            let axis = if x.oneway && y.oneway && !same_way { midline(&x.axis, &ya).0 } else if outranks(&x, &y) { x.axis.clone() } else { ya };
            let z = fuse(&x, &y, axis, same_way);
            drafts[i] = z;
            drafts.remove(j);
            continue;
        }
        // a place they share, where the close stretch begins
        let shared: Vec<usize> = [x.from, x.to].into_iter().filter(|n| *n == y.from || *n == y.to).filter(|n| !rc.contains_key(n)).collect();
        let mut done = false;
        for n in shared {
            let (xa, ya) = (from_node(&x, n), from_node(&y, n));
            let (lx, ly) = (geom::length(&xa), geom::length(&ya));
            // how far from n they run together
            let mut s = 0.0;
            while s < lx && geom::dist_to_line(&ya, geom::point_at(&xa, s).0) < CLOSE {
                s += 0.5;
            }
            let s = s.min(lx);
            if s < CLOSE_LEN {
                continue;
            }
            let px = geom::point_at(&xa, s).0;
            let (_, sy, _) = closest(&ya, px);
            let m = *next_node;
            *next_node += 1;
            let leaving = |d: &Draft| d.from == n;
            let same_flow = leaving(&x) == leaving(&y);
            // (parting this near the end of one: that one lies wholly along the other, so as
            // not to crowd a fork in just before its next junction)
            let x_along = lx - s < FORK_ROOM && lx - s <= ly - sy;
            let y_along = !x_along && ly - sy < FORK_ROOM;
            // (where along the other the one's far end lies: inside it, else no use)
            let sl = if x_along || y_along {
                let (short, long) = if x_along { (&x, &y) } else { (&y, &x) };
                let short_end = from_node(short, n);
                let long_axis = from_node(long, n);
                let sl = closest(&long_axis, short_end[short_end.len() - 1]).1;
                (CLOSE_LEN..geom::length(&long_axis) - 1.0).contains(&sl).then_some(sl)
            } else {
                None
            };
            if let Some(sl) = sl {
                // one lies wholly along the other: the other split where the first ends
                let (short, long) = if x_along { (&x, &y) } else { (&y, &x) };
                let far = if short.from == n { short.to } else { short.from };
                let (a, b) = split_at(long, n, sl, far);
                let pa = from_node(&a, n);
                let ps = from_node(short, n);
                // (the piece along the short one and the short one: one street, as it runs)
                let a_fwd = a.from == n;
                let s_fwd = short.from == n;
                let axis_n = if outranks(&a, short) { pa } else { ps };
                let mut z = fuse(&a, short, if a_fwd { axis_n.clone() } else { axis_n.iter().rev().copied().collect() }, a_fwd == s_fwd);
                if !a_fwd {
                    z.from = far;
                    z.to = n;
                }
                let (ki, kj) = if x_along { (j, i) } else { (i, j) };
                let (mut b, mut z) = (b, z);
                for d in [&mut b, &mut z] {
                    bring_start(&mut d.axis, pos_of(d.from, at));
                    bring_end(&mut d.axis, pos_of(d.to, at));
                }
                drafts[ki] = b;
                drafts[kj] = z;
                *next_node -= 1;
                done = true;
                break;
            }
            // a fork at m: the common stretch one street, each goes on from m
            let pm = (px + geom::point_at(&ya, sy).0) * 0.5;
            at.insert(m, pm);
            let (xc, xr) = split_at(&x, n, s, m);
            let (yc, yr) = split_at(&y, n, sy, m);
            let xc_axis = from_node(&xc, n);
            let yc_axis = from_node(&yc, n);
            let mut trunk_axis = midline(&xc_axis, &yc_axis).0;
            trunk_axis[0] = xc_axis[0];
            let k = trunk_axis.len() - 1;
            trunk_axis[k] = pm;
            let mut xn = xc.clone();
            if xn.from != n {
                xn = xn.reversed();
            }
            let mut yn = yc.clone();
            if yn.from != n {
                yn = yn.reversed();
            }
            let mut z = fuse(&xn, &yn, trunk_axis, same_flow);
            z.oneway = x.oneway && y.oneway && same_flow;
            if z.oneway && !leaving(&x) {
                // (both run in to n: the trunk runs from m to n)
                z = Draft { from: m, to: n, axis: z.axis.iter().rev().copied().collect(), info: z.info.reversed(), ..z };
            }
            let mut xr = xr;
            let mut yr = yr;
            for r in [&mut xr, &mut yr] {
                if r.from == m {
                    bring_start(&mut r.axis, pm);
                } else {
                    bring_end(&mut r.axis, pm);
                }
            }
            drafts[i] = xr;
            drafts[j] = yr;
            drafts.push(z);
            done = true;
            break;
        }
        if !done {
            skip.insert((x.ways.clone(), y.ways.clone()));
        }
    }
}

/// The streets at each node: (draft, at its end).
fn draft_incidence(drafts: &[Draft]) -> BTreeMap<usize, Vec<(usize, bool)>> {
    let mut m: BTreeMap<usize, Vec<(usize, bool)>> = BTreeMap::new();
    for (i, d) in drafts.iter().enumerate() {
        if d.ring.is_some() {
            continue;
        }
        m.entry(d.from).or_default().push((i, false));
        m.entry(d.to).or_default().push((i, true));
    }
    m
}

/// Service roads lying along a street (a car park's way in beside the kerb, a lay-by): seven
/// tenths of them within the street's half width + 4 m of its axis, running its way.
fn drop_service_alongside(drafts: &mut Vec<Draft>) {
    let mut grid = geom::Grid::new(30.0);
    let mut segs: Vec<(usize, V2, V2)> = Vec::new();
    for (i, d) in drafts.iter().enumerate() {
        if d.ring.is_some() || d.kind.class() >= 2 {
            continue;
        }
        for w in d.axis.windows(2) {
            grid.insert(segs.len(), Bbox::of(w));
            segs.push((i, w[0], w[1]));
        }
    }
    let cos = 30f64.to_radians().cos();
    let mut drop = vec![false; drafts.len()];
    for (i, d) in drafts.iter().enumerate() {
        if d.ring.is_some() || !matches!(d.kind, Kind::Service | Kind::Track) {
            continue;
        }
        let (smp, _) = mid_samples(&d.axis, 2.0);
        let mut near = 0;
        for &(p, t) in &smp {
            let hit = grid.query(Bbox::of(&[p]).grow(30.0)).into_iter().any(|si| {
                let (j, a, b) = segs[si];
                let s = &drafts[j];
                s.level() == d.level() && geom::dist_to_segment(p, a, b) <= s.half_band() + 4.0 && (b - a).normalize_or(V2::Y).dot(t).abs() >= cos
            });
            if hit {
                near += 1;
            }
        }
        if near as f64 >= 0.7 * smp.len() as f64 {
            drop[i] = true;
        }
    }
    let mut k = 0;
    drafts.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
}

/// Road stubs under 12 m with a free end, off a junction (under 5 m when that end is on the
/// map's edge).
fn drop_stubs(drafts: &mut Vec<Draft>, map_edge: &BTreeSet<usize>, rc: &BTreeMap<usize, usize>) {
    let inc = draft_incidence(drafts);
    let deg = |n: usize| inc.get(&n).map(|v| v.len()).unwrap_or(0) + usize::from(rc.contains_key(&n)) * 2;
    let mut drop = vec![false; drafts.len()];
    for (i, d) in drafts.iter().enumerate() {
        if d.ring.is_some() || d.len() >= 12.0 {
            continue;
        }
        for (free, other) in [(d.from, d.to), (d.to, d.from)] {
            // (a few metres running off the map from a junction: nothing to lay)
            let edge_scrap = map_edge.contains(&free) && d.len() < 5.0;
            if deg(free) == 1 && (!map_edge.contains(&free) || edge_scrap) && deg(other) >= 3 {
                drop[i] = true;
            }
        }
    }
    let mut k = 0;
    drafts.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
}

/// Service roads and tracks that meet no other road, under 35 m in all.
fn drop_isolated_service(drafts: &mut Vec<Draft>) {
    let mut uf = Uf::default();
    let mut id: BTreeMap<usize, usize> = BTreeMap::new();
    for d in drafts.iter() {
        for n in [d.from, d.to] {
            id.entry(n).or_insert_with(|| uf.add());
        }
    }
    for d in drafts.iter() {
        uf.union(id[&d.from], id[&d.to]);
    }
    let mut total: BTreeMap<usize, (f64, bool)> = BTreeMap::new();
    for d in drafts.iter() {
        let r = uf.find(id[&d.from]);
        let e = total.entry(r).or_insert((0.0, true));
        e.0 += d.len();
        e.1 &= matches!(d.kind, Kind::Service | Kind::Track) && d.ring.is_none();
    }
    drafts.retain(|d| {
        let r = uf.find(id[&d.from]);
        let (len, service) = total[&r];
        !(service && len < 35.0)
    });
}

/// Two streets meeting end to end at a node no other street meets, agreeing (kind, link,
/// one-way sense, divided, layer, bridge, tunnel): one street.
fn rejoin(drafts: &mut Vec<Draft>, map_edge: &BTreeSet<usize>, rc: &BTreeMap<usize, usize>) {
    loop {
        let inc = draft_incidence(drafts);
        let mut done = false;
        for (&n, v) in &inc {
            if v.len() != 2 || map_edge.contains(&n) || rc.contains_key(&n) || v[0].0 == v[1].0 {
                continue;
            }
            // (i the one running in, when one does)
            let (i, j) = if drafts[v[0].0].to == n { (v[0].0, v[1].0) } else { (v[1].0, v[0].0) };
            let (x, y) = (&drafts[i], &drafts[j]);
            if (x.kind, x.link, x.oneway, x.divided.is_some(), x.level()) != (y.kind, y.link, y.oneway, y.divided.is_some(), y.level()) {
                continue;
            }
            // x runs into n, y out of it
            let x = if x.to == n { x.clone() } else if x.oneway { continue } else { x.reversed() };
            let y = if y.from == n { y.clone() } else if y.oneway { continue } else { y.reversed() };
            if x.to != n || y.from != n || x.from == y.to {
                continue;
            }
            let (lx, ly) = (x.len(), y.len());
            let mut z = if lx >= ly { x.clone() } else { y.clone() };
            z.from = x.from;
            z.to = y.to;
            z.axis = x.axis.clone();
            z.axis.extend(y.axis.iter().skip(1).copied());
            z.axis.dedup_by(|a, b| (*a - *b).length() < 1e-6);
            z.divided = match (x.divided, y.divided) {
                (Some(a), Some(b)) => Some((a * lx + b * ly) / (lx + ly).max(1e-9)),
                _ => None,
            };
            z.ways = x.ways.clone();
            for w in &y.ways {
                if !z.ways.contains(w) {
                    z.ways.push(*w);
                }
            }
            let (lo, hi) = (i.min(j), i.max(j));
            drafts.remove(hi);
            drafts[lo] = z;
            done = true;
            break;
        }
        if !done {
            break;
        }
    }
}

/// Slip roads meeting their main road at a shallow angle where it runs straight through (and
/// forks where two roads made one part at a shallow angle). The ramp is the slip road where
/// there is one, else the lesser road.
fn merges(net: &StreetNet) -> Vec<Merge> {
    let inc = net.incidence();
    let mut out = Vec::new();
    for (n, v) in inc.iter().enumerate() {
        if v.len() != 3 || net.rings.iter().any(|r| r.node == n) {
            continue;
        }
        let leaving = |&(s, at_end): &(usize, bool)| geom::end_heading(&net.streets[s].axis, at_end, 20.0);
        // candidates for the ramp: slip roads first, then the least important
        let mut cand: Vec<(usize, bool)> = v.clone();
        cand.sort_by_key(|&(s, _)| (!net.streets[s].link, net.streets[s].kind.rank(), s));
        for ramp in cand {
            let main: Vec<(usize, bool)> = v.iter().copied().filter(|x| *x != ramp).collect();
            let (h0, h1) = (leaving(&main[0]), leaving(&main[1]));
            // (straight through: leaving opposite ways)
            if geom::turn(h0, h1).abs() < 180.0 - MERGE_ANGLE {
                continue;
            }
            let hr = leaving(&ramp);
            let (t0, t1) = (geom::turn(hr, h0).abs(), geom::turn(hr, h1).abs());
            if t0.min(t1) >= MERGE_ANGLE {
                continue;
            }
            let (along, other) = if t0 <= t1 { (main[0], main[1]) } else { (main[1], main[0]) };
            let rs = &net.streets[ramp.0];
            let ms = &net.streets[along.0];
            // (not a slip road: only one-way roads forking or joining)
            if !rs.link && !(rs.oneway && ms.oneway) {
                continue;
            }
            // the ramp leaves here when it runs out of the node (or the road it runs beside does)
            let diverge = if rs.oneway { !ramp.1 } else if ms.oneway { !along.1 } else { !ramp.1 };
            let (main_in, main_out) = if diverge { (other.0, along.0) } else { (along.0, other.0) };
            out.push(Merge { node: n, main_in, main_out, ramp: ramp.0, diverge });
            break;
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Paths and sidewalks.

/// A path edge that may be a street's sidewalk drawn apart (`footway=sidewalk`, or a footway
/// that says nothing).
fn may_be_sidewalk(e: &Edge) -> bool {
    let fw = e.tag("footway");
    fw == "sidewalk" || (e.kind == Kind::Footway && fw.is_empty() && e.tag("highway") == "footway")
}

fn is_crossing(e: &Edge) -> bool {
    e.tag("footway") == "crossing" || e.tag("cycleway") == "crossing" || e.tag("path") == "crossing" || e.tag("highway") == "crossing"
}

/// The footways that are streets' sidewalks taken into them (the street's side gets
/// `Sidewalk::Yes(width)`); the other path edges chained into lines, cut where they cross a
/// carriageway (that piece a crossing). Returns the paths and how many edges were taken.
fn paths(g: &Graph, net: &mut StreetNet) -> (Vec<PathLine>, usize) {
    let mut grid = geom::Grid::new(30.0);
    let mut segs: Vec<(usize, V2, V2)> = Vec::new();
    for (i, s) in net.streets.iter().enumerate() {
        if s.ring.is_some() {
            continue;
        }
        for w in s.axis.windows(2) {
            grid.insert(segs.len(), Bbox::of(w));
            segs.push((i, w[0], w[1]));
        }
    }
    let half = |s: &Street| half_roadway(s.kind, s.oneway || s.divided.is_some(), s.lanes, if s.divided.is_some() { None } else { s.width });
    let cos = 25f64.to_radians().cos();
    let mut taken = vec![false; g.edges.len()];
    // (street, side) → (metres, width·metres)
    let mut widths: BTreeMap<(usize, usize), (f64, f64)> = BTreeMap::new();
    for (ei, e) in g.edges.iter().enumerate() {
        if e.kind.is_road() || !may_be_sidewalk(e) || is_crossing(e) {
            continue;
        }
        let (smp, w) = mid_samples(&e.pts, 2.0);
        let mut votes: BTreeMap<(usize, usize), Vec<f64>> = BTreeMap::new();
        for &(p, t) in &smp {
            let mut best: Option<(f64, usize, usize)> = None;
            for si in grid.query(Bbox::of(&[p]).grow(30.0)) {
                let (s, a, b) = segs[si];
                let st = &net.streets[s];
                if st.layer != e.layer {
                    continue;
                }
                let q = geom::closest_on_segment(p, a, b);
                let dir = (b - a).normalize_or(V2::Y);
                if dir.dot(t).abs() < cos {
                    continue;
                }
                // (beside the segment, not off its end)
                let along = (p - a).dot(dir);
                if along < -1.0 || along > (b - a).length() + 1.0 {
                    continue;
                }
                let off = (p - q).length() - st.divided.map(|d| d * 0.5).unwrap_or(0.0);
                if !(2.0..=15.0).contains(&off) {
                    continue;
                }
                let side = if dir.perp_dot(p - a) > 0.0 { 0 } else { 1 };
                if best.is_none_or(|bb| off < bb.0) {
                    best = Some((off, s, side));
                }
            }
            if let Some((off, s, side)) = best {
                votes.entry((s, side)).or_default().push(off);
            }
        }
        let Some((key, offs)) = votes.into_iter().max_by(|x, y| x.1.len().cmp(&y.1.len()).then(y.0.cmp(&x.0))) else { continue };
        if (offs.len() as f64) < 0.7 * smp.len() as f64 {
            continue;
        }
        let mut o = offs.clone();
        o.sort_by(f64::total_cmp);
        let dist = o[o.len() / 2];
        let width = (dist - half(&net.streets[key.0])).clamp(1.5, 5.0);
        let l = w * smp.len() as f64;
        let e = widths.entry(key).or_insert((0.0, 0.0));
        e.0 += l;
        e.1 += width * l;
        taken[ei] = true;
    }
    for ((s, side), (l, wl)) in &widths {
        let st = &mut net.streets[*s];
        if !matches!(st.sidewalk[*side], Sidewalk::Yes(Some(_))) {
            st.sidewalk[*side] = Sidewalk::Yes(Some(((wl / l) * 4.0).round() / 4.0));
        }
    }
    let absorbed = taken.iter().filter(|t| **t).count();

    // the rest chained through nodes two of them meet at
    let left: Vec<usize> = (0..g.edges.len()).filter(|&e| !g.edges[e].kind.is_road() && !taken[e]).collect();
    let mut at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &e in &left {
        at.entry(g.edges[e].a).or_default().push(e);
        at.entry(g.edges[e].b).or_default().push(e);
    }
    let same = |x: &Edge, y: &Edge| (x.kind, x.layer, x.bridge, x.tunnel, is_crossing(x)) == (y.kind, y.layer, y.bridge, y.tunnel, is_crossing(y));
    let next = |e: usize, n: usize| -> Option<usize> {
        let v = at.get(&n)?;
        if v.len() != 2 || g.nodes[n].map_edge {
            return None;
        }
        let f = if v[0] == e { v[1] } else { v[0] };
        (f != e && same(&g.edges[e], &g.edges[f])).then_some(f)
    };
    let mut seen = vec![false; g.edges.len()];
    let mut lines: Vec<(Vec<V2>, usize)> = Vec::new();
    for &e0 in &left {
        if seen[e0] {
            continue;
        }
        seen[e0] = true;
        let mut pts: std::collections::VecDeque<V2> = g.edges[e0].pts.iter().copied().collect();
        let (mut e, mut n) = (e0, g.edges[e0].b);
        while let Some(f) = next(e, n) {
            if seen[f] {
                break;
            }
            seen[f] = true;
            let fe = &g.edges[f];
            if fe.a == n {
                pts.extend(fe.pts.iter().skip(1));
            } else {
                pts.extend(fe.pts.iter().rev().skip(1));
            }
            n = fe.other(n);
            e = f;
        }
        let (mut e, mut n) = (e0, g.edges[e0].a);
        while let Some(f) = next(e, n) {
            if seen[f] {
                break;
            }
            seen[f] = true;
            let fe = &g.edges[f];
            if fe.b == n {
                for p in fe.pts.iter().rev().skip(1) {
                    pts.push_front(*p);
                }
            } else {
                for p in fe.pts.iter().skip(1) {
                    pts.push_front(*p);
                }
            }
            n = fe.other(n);
            e = f;
        }
        let mut v: Vec<V2> = pts.into_iter().collect();
        v.dedup_by(|a, b| (*a - *b).length() < 1e-6);
        if v.len() >= 2 {
            lines.push((v, e0));
        }
    }

    // cut where they cross a carriageway
    let mut out = Vec::new();
    for (pts, e0) in lines {
        let e = &g.edges[e0];
        let make = |pts: Vec<V2>, crossing: bool| PathLine { pts, kind: e.kind, crossing, layer: e.layer, bridge: e.bridge, tunnel: e.tunnel, way: e.way };
        if is_crossing(e) {
            out.push(make(pts, true));
            continue;
        }
        let len = geom::length(&pts);
        let mut ranges: Vec<(f64, f64)> = Vec::new();
        if !e.bridge && !e.tunnel {
            let mut s = 0.0;
            for w in pts.windows(2) {
                let l = (w[1] - w[0]).length();
                for si in grid.query(Bbox::of(w)) {
                    let (st, a, b) = segs[si];
                    let street = &net.streets[st];
                    if street.layer != e.layer || street.bridge || street.tunnel {
                        continue;
                    }
                    if let Some((t, _)) = geom::seg_cross(w[0], w[1], a, b) {
                        let x = s + t * l;
                        if x > 0.5 && x < len - 0.5 {
                            let h = half(street) + street.divided.map(|d| d * 0.5).unwrap_or(0.0) + 2.0;
                            ranges.push((x - h, x + h));
                        }
                    }
                }
                s += l;
            }
        }
        if ranges.is_empty() {
            out.push(make(pts, false));
            continue;
        }
        ranges.sort_by(|x, y| x.0.total_cmp(&y.0));
        let mut merged: Vec<(f64, f64)> = Vec::new();
        for (a, b) in ranges {
            let (a, b) = (a.max(0.0), b.min(len));
            match merged.last_mut() {
                Some(l) if a <= l.1 => l.1 = l.1.max(b),
                _ => merged.push((a, b)),
            }
        }
        let covered: f64 = merged.iter().map(|r| r.1 - r.0).sum();
        if covered >= 0.7 * len {
            out.push(make(pts, true));
            continue;
        }
        let mut s = 0.0;
        for (a, b) in merged {
            if a - s > 0.5 {
                out.push(make(geom::sub(&pts, s, a), false));
            }
            if b - a > 0.5 {
                out.push(make(geom::sub(&pts, a, b), true));
            }
            s = b;
        }
        if len - s > 0.5 {
            out.push(make(geom::sub(&pts, s, len), false));
        }
    }
    out.retain(|p| p.pts.len() >= 2);
    (out, absorbed)
}
