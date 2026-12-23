//! Stage A — topology. OSM's ways read into one clean planar graph: nodes where ways meet,
//! edges between them, each edge classified. Nothing here moves geometry more than OSM's own
//! noise needs; what it decides is *what is connected to what*.
//!
//! Owner: the topology agent. See `docs/roadnet.md` for the contract.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::geom::{self, Bbox, V2};
use crate::input::{Input, Tags, Way};

/// What a way is, as the designer treats it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Kind {
    Motorway,
    Trunk,
    Primary,
    Secondary,
    Tertiary,
    Unclassified,
    Residential,
    LivingStreet,
    /// A yard's drive, a car park's way in, a depot's road.
    Service,
    Track,
    /// A road only buses use.
    Busway,
    /// Paths (never carriageways).
    Footway,
    Cycleway,
    Path,
    Steps,
    Pedestrian,
}

impl Kind {
    /// From `highway=*` (a `_link` reads as its road's kind; see [`Edge::link`]).
    pub fn of(highway: &str) -> Option<Kind> {
        Some(match highway.trim_end_matches("_link") {
            "motorway" => Kind::Motorway,
            "trunk" => Kind::Trunk,
            "primary" => Kind::Primary,
            "secondary" => Kind::Secondary,
            "tertiary" => Kind::Tertiary,
            "unclassified" | "road" => Kind::Unclassified,
            "residential" => Kind::Residential,
            "living_street" => Kind::LivingStreet,
            "service" => Kind::Service,
            "track" => Kind::Track,
            "busway" | "bus_guideway" => Kind::Busway,
            "footway" | "sidewalk" | "crossing" => Kind::Footway,
            "cycleway" => Kind::Cycleway,
            "path" | "bridleway" => Kind::Path,
            "steps" => Kind::Steps,
            "pedestrian" => Kind::Pedestrian,
            _ => return None,
        })
    }

    /// A road cars drive on (not a path).
    pub fn is_road(self) -> bool {
        !matches!(self, Kind::Footway | Kind::Cycleway | Kind::Path | Kind::Steps | Kind::Pedestrian)
    }

    /// 0 main roads (motorway…secondary), 1 streets (tertiary…living street, busway),
    /// 2 service roads and tracks, 3 paths.
    pub fn class(self) -> u8 {
        match self {
            Kind::Motorway | Kind::Trunk | Kind::Primary | Kind::Secondary => 0,
            Kind::Tertiary | Kind::Unclassified | Kind::Residential | Kind::LivingStreet | Kind::Busway => 1,
            Kind::Service | Kind::Track => 2,
            _ => 3,
        }
    }

    /// Rank for "which road is the major one" (higher: more important).
    pub fn rank(self) -> u8 {
        match self {
            Kind::Motorway => 10,
            Kind::Trunk => 9,
            Kind::Primary => 8,
            Kind::Secondary => 7,
            Kind::Tertiary => 6,
            Kind::Unclassified => 5,
            Kind::Residential => 4,
            Kind::Busway => 4,
            Kind::LivingStreet => 3,
            Kind::Service => 2,
            Kind::Track => 1,
            _ => 0,
        }
    }
}

/// A node of the graph: where ways meet, a way ends, or the map's edge cuts a way.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Node {
    pub at: V2,
    /// The OSM nodes merged into it.
    pub osm: Vec<i64>,
    /// `highway=traffic_signals` on it or within a few metres (not a pedestrian crossing's own).
    pub signals: bool,
    /// A `highway=crossing` node on a road here.
    pub crossing: bool,
    /// `highway=mini_roundabout`.
    pub mini_roundabout: bool,
    /// Made where the map's edge cuts a way (the road runs on past the map).
    pub map_edge: bool,
}

/// An edge: a piece of one way between two nodes (no node of degree ≥ 3 inside it).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Edge {
    pub a: usize,
    pub b: usize,
    /// From node `a` to node `b`, both included (pts[0] == nodes[a].at, last == nodes[b].at).
    pub pts: Vec<V2>,
    pub kind: Kind,
    /// `*_link`: a slip road.
    pub link: bool,
    /// One way, a → b (`oneway=-1` is turned round; motorways and roundabouts are one way).
    pub oneway: bool,
    /// `junction=roundabout|circular`.
    pub roundabout: bool,
    pub layer: i8,
    pub bridge: bool,
    pub tunnel: bool,
    /// The OSM way it is a piece of.
    pub way: i64,
    /// That way's tags (oneway=-1 already turned round: sidewalk:left/right and
    /// lanes:forward/backward swapped to match a → b).
    pub tags: Tags,
}

impl Edge {
    pub fn tag(&self, k: &str) -> &str {
        self.tags.get(k).map(|s| s.as_str()).unwrap_or("")
    }

    pub fn other(&self, n: usize) -> usize {
        if self.a == n { self.b } else { self.a }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
}

impl Graph {
    /// The edges at each node.
    pub fn incidence(&self) -> Vec<Vec<usize>> {
        let mut v = vec![Vec::new(); self.nodes.len()];
        for (i, e) in self.edges.iter().enumerate() {
            v[e.a].push(i);
            if e.b != e.a {
                v[e.b].push(i);
            }
        }
        v
    }
}

/// `highway=*` values that are no ways anyone drives or walks along.
const NOT_WAYS: &[&str] = &["construction", "proposed", "planned", "abandoned", "razed", "platform", "corridor", "elevator", "raceway", "bus_stop", "services", "rest_area", "disused"];

/// OSM nodes of roads closer than this are one node (m).
const MERGE: f64 = 1.0;
/// Road edges shorter than this collapse into a node (m).
const SHORT_EDGE: f64 = 0.5;

/// What a way is taken as (kind, slip road), None: not a way of the network.
pub fn classify(w: &Way) -> Option<(Kind, bool)> {
    let hw = w.tag("highway");
    if hw.is_empty() || NOT_WAYS.contains(&hw) || w.tag("area") == "yes" || w.pts.len() < 2 || w.pts.len() != w.nodes.len() {
        return None;
    }
    if matches!(w.tag("service"), "parking_aisle" | "drive-through" | "emergency_access") {
        return None;
    }
    let mut kind = Kind::of(hw)?;
    let bus = ["bus", "psv", "trolleybus"].iter().any(|k| matches!(w.tag(k), "yes" | "designated"));
    if bus && matches!(kind, Kind::Pedestrian | Kind::Footway | Kind::Service) {
        kind = Kind::Busway;
    }
    Some((kind, hw.ends_with("_link")))
}

/// A way's one-way sense: 1 along its nodes, -1 against them, 0 both ways.
fn oneway_sense(w: &Way, kind: Kind, roundabout: bool) -> i8 {
    match w.tag("oneway") {
        "yes" | "true" | "1" => 1,
        "-1" | "reverse" => -1,
        "no" | "false" | "0" => 0,
        _ if kind == Kind::Motorway || roundabout => 1,
        _ => 0,
    }
}

/// Tags as seen from a way's other end: `:left`/`:right` and `:forward`/`:backward` swapped.
fn turned(tags: &Tags) -> Tags {
    tags.iter()
        .map(|(k, v)| {
            let k2: Vec<&str> = k
                .split(':')
                .map(|p| match p {
                    "left" => "right",
                    "right" => "left",
                    "forward" => "backward",
                    "backward" => "forward",
                    p => p,
                })
                .collect();
            (k2.join(":"), v.clone())
        })
        .collect()
}

/// A tag read as an integer layer (`layer=-1`), 0 when absent or unreadable.
fn layer_of(w: &Way) -> i8 {
    w.tag("layer").trim().parse::<f64>().map(|v| v.round().clamp(-5.0, 5.0) as i8).unwrap_or(0)
}

fn flag(v: &str) -> bool {
    !v.is_empty() && v != "no"
}

/// The part of the segment a–b inside the box: (t0, t1) along it (Liang–Barsky).
fn clip_seg(a: V2, b: V2, bx: &Bbox) -> Option<(f64, f64)> {
    let d = b - a;
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-d.x, a.x - bx.min.x), (d.x, bx.max.x - a.x), (-d.y, a.y - bx.min.y), (d.y, bx.max.y - a.y)] {
        if p.abs() < 1e-15 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                if r > t1 {
                    return None;
                }
                t0 = t0.max(r);
            } else {
                if r < t0 {
                    return None;
                }
                t1 = t1.min(r);
            }
        }
    }
    Some((t0, t1))
}

/// A vertex's identity before nodes are made: an OSM node, or a point the clip made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum Key {
    Osm(i64),
    Cut(u32),
}

#[derive(Clone, Copy, Debug)]
struct Vert {
    key: Key,
    p: V2,
    /// Made where the clip cut the way.
    edge: bool,
    /// The graph node, once there is one.
    node: Option<usize>,
}

/// One way's piece inside the clip, with what is known of the way.
struct Piece {
    way: usize,
    road: bool,
    level: (i8, bool, bool),
    verts: Vec<Vert>,
}

/// The way's level: (layer, bridge, tunnel). Two ways meet on the plane only on one level.
fn at_grade(l: (i8, bool, bool)) -> bool {
    !l.1 && !l.2
}

/// Union-find over indices.
struct Uf(Vec<usize>);

impl Uf {
    fn new(n: usize) -> Uf {
        Uf((0..n).collect())
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.0[x] != x {
            self.0[x] = self.0[self.0[x]];
            x = self.0[x];
        }
        x
    }
    /// Joined; the smaller index stays the root (so results do not depend on the order).
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            let (lo, hi) = (a.min(b), a.max(b));
            self.0[hi] = lo;
        }
    }
}

fn cell(p: V2, size: f64) -> (i64, i64) {
    ((p.x / size).floor() as i64, (p.y / size).floor() as i64)
}

/// The graph of every highway way in the input (roads and paths), cleaned:
/// see `docs/roadnet.md`, stage A. An empty clip (`Bbox::EMPTY`) takes everything.
pub fn build(input: &Input) -> Graph {
    // the ways taken, in id order, each turned to run its one-way sense
    struct W {
        id: i64,
        kind: Kind,
        link: bool,
        oneway: bool,
        roundabout: bool,
        level: (i8, bool, bool),
        tags: Tags,
        nodes: Vec<i64>,
        pts: Vec<V2>,
    }
    let mut ways: Vec<W> = Vec::new();
    let mut order: Vec<&Way> = input.ways.iter().collect();
    order.sort_by_key(|w| w.id);
    for w in order {
        let Some((kind, link)) = classify(w) else { continue };
        if w.pts.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) {
            continue;
        }
        let roundabout = matches!(w.tag("junction"), "roundabout" | "circular");
        let sense = if kind.is_road() { oneway_sense(w, kind, roundabout) } else { 0 };
        let (mut nodes, mut pts, mut tags) = (w.nodes.clone(), w.pts.clone(), w.tags.clone());
        if sense < 0 {
            nodes.reverse();
            pts.reverse();
            tags = turned(&tags);
            tags.insert("oneway".into(), "yes".into());
        }
        let level = (layer_of(w), flag(w.tag("bridge")), flag(w.tag("tunnel")) && w.tag("tunnel") != "building_passage");
        ways.push(W { id: w.id, kind, link, oneway: sense != 0, roundabout, level, tags, nodes, pts });
    }

    // the clip: each way's pieces inside it
    let clip = input.clip;
    let no_clip = !(clip.min.x <= clip.max.x && clip.min.y <= clip.max.y);
    let mut pieces: Vec<Piece> = Vec::new();
    let mut cuts = 0u32;
    for (wi, w) in ways.iter().enumerate() {
        let road = w.kind.is_road();
        let osm = |i: usize, edge: bool| Vert { key: Key::Osm(w.nodes[i]), p: w.pts[i], edge, node: None };
        if no_clip {
            let verts: Vec<Vert> = (0..w.pts.len()).map(|i| osm(i, false)).collect();
            pieces.push(Piece { way: wi, road, level: w.level, verts });
            continue;
        }
        let mut cur: Vec<Vert> = Vec::new();
        let mut cut = |p: V2| {
            cuts += 1;
            Vert { key: Key::Cut(cuts), p, edge: true, node: None }
        };
        for i in 0..w.pts.len() - 1 {
            let (a, b) = (w.pts[i], w.pts[i + 1]);
            match clip_seg(a, b, &clip) {
                Some((t0, t1)) if t1 - t0 > 1e-9 && (b - a).length() * (t1 - t0) > 1e-6 => {
                    if cur.is_empty() {
                        cur.push(if t0 > 1e-9 { cut(a.lerp(b, t0)) } else { osm(i, i > 0) });
                    }
                    if t1 < 1.0 - 1e-9 {
                        cur.push(cut(a.lerp(b, t1)));
                        pieces.push(Piece { way: wi, road, level: w.level, verts: std::mem::take(&mut cur) });
                    } else {
                        cur.push(osm(i + 1, false));
                    }
                }
                _ => {
                    if !cur.is_empty() {
                        if let Some(v) = cur.last_mut() {
                            v.edge = true;
                        }
                        pieces.push(Piece { way: wi, road, level: w.level, verts: std::mem::take(&mut cur) });
                    }
                }
            }
        }
        if !cur.is_empty() {
            pieces.push(Piece { way: wi, road, level: w.level, verts: cur });
        }
    }
    pieces.retain(|p| p.verts.len() >= 2);

    // which keys matter: way ends, keys used twice, where the clip cut
    let mut road_uses: BTreeMap<Key, usize> = BTreeMap::new();
    let mut path_uses: BTreeMap<Key, usize> = BTreeMap::new();
    let mut levels: BTreeMap<Key, BTreeSet<(i8, bool, bool)>> = BTreeMap::new();
    let mut key_ways: BTreeMap<Key, BTreeSet<usize>> = BTreeMap::new();
    let mut pos: BTreeMap<Key, V2> = BTreeMap::new();
    let mut edge_key: BTreeSet<Key> = BTreeSet::new();
    for pc in &pieces {
        let n = pc.verts.len();
        for (i, v) in pc.verts.iter().enumerate() {
            let uses = if pc.road { &mut road_uses } else { &mut path_uses };
            // an end counts twice: an end is always a node
            *uses.entry(v.key).or_default() += if i == 0 || i == n - 1 { 2 } else { 1 };
            pos.entry(v.key).or_insert(v.p);
            if pc.road {
                levels.entry(v.key).or_default().insert(pc.level);
                key_ways.entry(v.key).or_default().insert(pc.way);
            }
            if v.edge {
                edge_key.insert(v.key);
            }
        }
    }
    let road_sig: BTreeSet<Key> = road_uses.iter().filter(|(k, u)| **u >= 2 || path_uses.contains_key(k) || matches!(k, Key::Cut(_))).map(|(k, _)| *k).collect();

    // road nodes: the significant keys, those within MERGE of each other made one
    let mut nodes: Vec<Node> = Vec::new();
    let mut members: Vec<Vec<Key>> = Vec::new();
    let mut node_of: BTreeMap<Key, usize> = BTreeMap::new();
    let mut grid: std::collections::HashMap<(i64, i64), Vec<usize>> = Default::default();
    let near = |grid: &std::collections::HashMap<(i64, i64), Vec<usize>>, nodes: &[Node], p: V2, ok: &dyn Fn(usize) -> bool| -> Option<usize> {
        let c = cell(p, MERGE);
        let mut best: Option<(f64, usize)> = None;
        for dx in -1..=1 {
            for dy in -1..=1 {
                for &n in grid.get(&(c.0 + dx, c.1 + dy)).into_iter().flatten() {
                    let d = (nodes[n].at - p).length();
                    if d < MERGE && ok(n) && best.is_none_or(|(bd, bn)| d < bd || (d == bd && n < bn)) {
                        best = Some((d, n));
                    }
                }
            }
        }
        best.map(|b| b.1)
    };
    let mut node_levels: Vec<BTreeSet<(i8, bool, bool)>> = Vec::new();
    let mut node_ways: Vec<BTreeSet<usize>> = Vec::new();
    for &k in &road_sig {
        let p = pos[&k];
        let lv = levels.get(&k).cloned().unwrap_or_default();
        let found = near(&grid, &nodes, p, &|n| node_levels[n].intersection(&lv).next().is_some());
        let n = match found {
            Some(n) => n,
            None => {
                nodes.push(Node { at: p, ..Default::default() });
                members.push(Vec::new());
                node_levels.push(BTreeSet::new());
                node_ways.push(BTreeSet::new());
                grid.entry(cell(p, MERGE)).or_default().push(nodes.len() - 1);
                nodes.len() - 1
            }
        };
        members[n].push(k);
        node_levels[n].extend(lv);
        node_ways[n].extend(key_ways.get(&k).into_iter().flatten().copied());
        node_of.insert(k, n);
    }
    // a road's vertex within MERGE of another way's node, on its level, is that node
    for k in road_uses.keys() {
        if node_of.contains_key(k) {
            continue;
        }
        let p = pos[k];
        let lv = levels.get(k).cloned().unwrap_or_default();
        let kw = key_ways.get(k).cloned().unwrap_or_default();
        if let Some(n) = near(&grid, &nodes, p, &|n| node_levels[n].intersection(&lv).next().is_some() && node_ways[n].is_disjoint(&kw)) {
            members[n].push(*k);
            node_ways[n].extend(kw.iter().copied());
            node_of.insert(*k, n);
        }
    }
    // node positions: the mean of what they were made of
    for (n, m) in members.iter().enumerate() {
        if !m.is_empty() {
            let s: V2 = m.iter().map(|k| pos[k]).sum();
            nodes[n].at = s / m.len() as f64;
        }
    }
    for pc in pieces.iter_mut().filter(|p| p.road) {
        for v in &mut pc.verts {
            if let Some(&n) = node_of.get(&v.key) {
                v.node = Some(n);
                v.p = nodes[n].at;
            }
        }
    }

    // a road's free end within MERGE of another road (no node there): joined to it
    snap_loose_ends(&mut pieces, &nodes);

    // roads crossing on one level with no node: a node where they cross
    planarise(&mut pieces, &mut nodes);

    // path nodes: ends, keys paths share, and where they touch a road
    let path_sig: BTreeSet<Key> = path_uses.iter().filter(|(k, u)| **u >= 2 || road_uses.contains_key(k) || matches!(k, Key::Cut(_))).map(|(k, _)| *k).collect();
    for pc in pieces.iter_mut().filter(|p| !p.road) {
        for v in &mut pc.verts {
            if !path_sig.contains(&v.key) {
                continue;
            }
            let n = match node_of.get(&v.key) {
                Some(&n) => n,
                None => {
                    nodes.push(Node { at: v.p, ..Default::default() });
                    node_of.insert(v.key, nodes.len() - 1);
                    nodes.len() - 1
                }
            };
            v.node = Some(n);
            v.p = nodes[n].at;
        }
    }
    // what each node was made of, where the clip cut
    for (k, &n) in &node_of {
        if let Key::Osm(id) = k {
            nodes[n].osm.push(*id);
        }
        if edge_key.contains(k) {
            nodes[n].map_edge = true;
        }
    }

    // edges: the pieces split at their nodes
    let mut edges: Vec<Edge> = Vec::new();
    for pc in &pieces {
        let w = &ways[pc.way];
        let mut start: Option<(usize, usize)> = None; // (vertex, node)
        for (i, v) in pc.verts.iter().enumerate() {
            let Some(n) = v.node else { continue };
            if let Some((si, sn)) = start {
                let mut pts: Vec<V2> = Vec::with_capacity(i - si + 1);
                for u in &pc.verts[si..=i] {
                    if pts.last().is_none_or(|q: &V2| (*q - u.p).length() > 1e-6) {
                        pts.push(u.p);
                    }
                }
                if pts.len() == 1 {
                    pts.push(pts[0]);
                }
                edges.push(Edge {
                    a: sn,
                    b: n,
                    pts,
                    kind: w.kind,
                    link: w.link,
                    oneway: w.oneway,
                    roundabout: w.roundabout,
                    layer: w.level.0,
                    bridge: w.level.1,
                    tunnel: w.level.2,
                    way: w.id,
                    tags: w.tags.clone(),
                });
            }
            start = Some((i, n));
        }
    }
    let mut g = Graph { nodes, edges };
    collapse_short(&mut g);
    split_loops(&mut g);
    drop_duplicates(&mut g);
    compact(&mut g);
    set_flags(&mut g, input);
    g
}

/// A road piece's free end (a node no other road uses) lying within [`MERGE`] of another road
/// piece of its level, not at one of that one's nodes: put on that road as a vertex of it, so
/// the two meet (OSM often leaves a drive's end just short of its street).
fn snap_loose_ends(pieces: &mut [Piece], nodes: &[Node]) {
    let mut uses = vec![0usize; nodes.len()];
    for pc in pieces.iter().filter(|p| p.road) {
        for v in &pc.verts {
            if let Some(n) = v.node {
                uses[n] += 1;
            }
        }
    }
    let mut grid = geom::Grid::new(20.0);
    let mut segs: Vec<(usize, usize)> = Vec::new();
    for (pi, pc) in pieces.iter().enumerate().filter(|(_, p)| p.road) {
        for s in 0..pc.verts.len() - 1 {
            grid.insert(segs.len(), Bbox::of(&[pc.verts[s].p, pc.verts[s + 1].p]));
            segs.push((pi, s));
        }
    }
    // (piece, segment, t, node) to insert
    let mut ins: Vec<(usize, usize, f64, usize)> = Vec::new();
    let mut done: BTreeSet<usize> = BTreeSet::new();
    for (pi, pc) in pieces.iter().enumerate().filter(|(_, p)| p.road) {
        for end in [pc.verts[0], pc.verts[pc.verts.len() - 1]] {
            let Some(n) = end.node else { continue };
            if uses[n] != 1 || end.edge || nodes[n].map_edge || done.contains(&n) {
                continue;
            }
            let mut best: Option<(f64, usize, usize, f64)> = None;
            for si in grid.query(Bbox::of(&[end.p]).grow(MERGE)) {
                let (qi, s) = segs[si];
                if qi == pi || pieces[qi].level != pc.level {
                    continue;
                }
                let (a, b) = (pieces[qi].verts[s], pieces[qi].verts[s + 1]);
                if a.node == Some(n) || b.node == Some(n) {
                    continue;
                }
                let q = geom::closest_on_segment(end.p, a.p, b.p);
                let d = (q - end.p).length();
                // (at a node of that road: OSM's node merging already joined what it could)
                let near_node = (a.node.is_some() && (a.p - q).length() < MERGE) || (b.node.is_some() && (b.p - q).length() < MERGE);
                if d < MERGE && !near_node && best.is_none_or(|bb| d < bb.0) {
                    let l = (b.p - a.p).length();
                    let t = if l > 1e-9 { (q - a.p).dot(b.p - a.p) / (l * l) } else { 0.0 };
                    best = Some((d, qi, s, t));
                }
            }
            if let Some((_, qi, s, t)) = best {
                ins.push((qi, s, t, n));
                done.insert(n);
            }
        }
    }
    insert_nodes(pieces, ins, nodes);
}

/// Vertices with nodes put into pieces: (piece, segment, t along it, node).
fn insert_nodes(pieces: &mut [Piece], mut ins: Vec<(usize, usize, f64, usize)>, nodes: &[Node]) {
    ins.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)).then(a.2.total_cmp(&b.2)).then(a.3.cmp(&b.3)));
    let mut i = 0;
    while i < ins.len() {
        let pi = ins[i].0;
        let mut j = i;
        while j < ins.len() && ins[j].0 == pi {
            j += 1;
        }
        let old = std::mem::take(&mut pieces[pi].verts);
        let mut out: Vec<Vert> = Vec::with_capacity(old.len() + j - i);
        let mut k = i;
        for (s, v) in old.iter().enumerate() {
            out.push(*v);
            while k < j && ins[k].1 == s {
                let n = ins[k].3;
                if out.last().is_none_or(|l| l.node != Some(n)) {
                    out.push(Vert { key: v.key, p: nodes[n].at, edge: false, node: Some(n) });
                }
                k += 1;
            }
        }
        pieces[pi].verts = out;
        i = j;
    }
}

/// Roads crossing on the plane (both at grade, one layer) with no node there: a node made
/// where they cross, put into both.
fn planarise(pieces: &mut [Piece], nodes: &mut Vec<Node>) {
    let mut grid = geom::Grid::new(25.0);
    let mut segs: Vec<(usize, usize)> = Vec::new();
    for (pi, pc) in pieces.iter().enumerate().filter(|(_, p)| p.road && at_grade(p.level)) {
        for s in 0..pc.verts.len() - 1 {
            grid.insert(segs.len(), Bbox::of(&[pc.verts[s].p, pc.verts[s + 1].p]));
            segs.push((pi, s));
        }
    }
    let mut ins: Vec<(usize, usize, f64, usize)> = Vec::new();
    for (i, &(pi, s)) in segs.iter().enumerate() {
        let (a, b) = (pieces[pi].verts[s], pieces[pi].verts[s + 1]);
        for j in grid.query(Bbox::of(&[a.p, b.p])) {
            if j <= i {
                continue;
            }
            let (qi, t) = segs[j];
            if pieces[qi].level.0 != pieces[pi].level.0 {
                continue;
            }
            if qi == pi && s.abs_diff(t) <= 1 {
                continue;
            }
            let (c, d) = (pieces[qi].verts[t], pieces[qi].verts[t + 1]);
            // (meeting at a node they share already)
            let shared = [a.node, b.node].iter().flatten().any(|n| c.node == Some(*n) || d.node == Some(*n));
            if shared {
                continue;
            }
            let Some((u, v)) = geom::seg_cross(a.p, b.p, c.p, d.p) else { continue };
            let x = a.p.lerp(b.p, u);
            // at a vertex that is a node already: that node; else a new one
            let existing = [a, b, c, d].iter().filter_map(|w| w.node.filter(|_| (w.p - x).length() < 0.05)).next();
            let n = match existing {
                Some(n) => n,
                None => {
                    nodes.push(Node { at: x, ..Default::default() });
                    nodes.len() - 1
                }
            };
            if ![a.node, b.node].contains(&Some(n)) {
                ins.push((pi, s, u, n));
            }
            if ![c.node, d.node].contains(&Some(n)) {
                ins.push((qi, t, v, n));
            }
        }
    }
    insert_nodes(pieces, ins, nodes);
}

/// Road edges shorter than [`SHORT_EDGE`] (and path edges as short) made one node with their
/// ends; edges then running from a node to itself and as short dropped.
fn collapse_short(g: &mut Graph) {
    let mut uf = Uf::new(g.nodes.len());
    for e in &g.edges {
        if e.a != e.b && geom::length(&e.pts) < SHORT_EDGE {
            uf.union(e.a, e.b);
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for n in 0..g.nodes.len() {
        groups.entry(uf.find(n)).or_default().push(n);
    }
    for (root, m) in &groups {
        if m.len() > 1 {
            let at = m.iter().map(|&n| g.nodes[n].at).sum::<V2>() / m.len() as f64;
            g.nodes[*root].at = at;
            for &n in m.iter().filter(|&&n| n != *root) {
                let (osm, edge) = (std::mem::take(&mut g.nodes[n].osm), g.nodes[n].map_edge);
                g.nodes[*root].osm.extend(osm);
                g.nodes[*root].map_edge |= edge;
            }
        }
    }
    for e in &mut g.edges {
        e.a = uf.find(e.a);
        e.b = uf.find(e.b);
        let (pa, pb) = (g.nodes[e.a].at, g.nodes[e.b].at);
        if let Some(f) = e.pts.first_mut() {
            *f = pa;
        }
        if let Some(l) = e.pts.last_mut() {
            *l = pb;
        }
    }
    g.edges.retain(|e| !(e.a == e.b && geom::length(&e.pts) < 4.0 * SHORT_EDGE));
}

/// An edge from a node back to itself (a closed way meeting nothing else on its way round)
/// split in two at its middle by a new node, so every edge joins two nodes.
fn split_loops(g: &mut Graph) {
    let n0 = g.edges.len();
    for i in 0..n0 {
        if g.edges[i].a != g.edges[i].b {
            continue;
        }
        let pts = g.edges[i].pts.clone();
        let half = geom::length(&pts) * 0.5;
        let (first, second) = (geom::sub(&pts, 0.0, half), geom::sub(&pts, half, f64::INFINITY));
        if first.len() < 2 || second.len() < 2 {
            continue;
        }
        g.nodes.push(Node { at: first[first.len() - 1], ..Default::default() });
        let m = g.nodes.len() - 1;
        let mut rest = g.edges[i].clone();
        g.edges[i].b = m;
        g.edges[i].pts = first;
        rest.a = m;
        rest.pts = second;
        g.edges.push(rest);
    }
}

/// Two edges between the same two nodes lying on each other (a way drawn twice): one kept,
/// the more important.
fn drop_duplicates(g: &mut Graph) {
    let mut by_pair: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    for (i, e) in g.edges.iter().enumerate() {
        by_pair.entry((e.a.min(e.b), e.a.max(e.b))).or_default().push(i);
    }
    let mut drop = vec![false; g.edges.len()];
    let close = |p: &[V2], q: &[V2]| {
        let l = geom::length(p);
        let n = (l / 2.0).ceil().max(1.0) as usize;
        (0..=n).all(|i| geom::dist_to_line(q, geom::point_at(p, l * i as f64 / n as f64).0) < 1.5)
    };
    for v in by_pair.values().filter(|v| v.len() > 1) {
        for (x, &i) in v.iter().enumerate() {
            for &j in &v[x + 1..] {
                if drop[i] || drop[j] {
                    continue;
                }
                let (ei, ej) = (&g.edges[i], &g.edges[j]);
                if ei.kind.is_road() != ej.kind.is_road() || (ei.layer, ei.bridge, ei.tunnel) != (ej.layer, ej.bridge, ej.tunnel) {
                    continue;
                }
                if close(&ei.pts, &ej.pts) && close(&ej.pts, &ei.pts) {
                    // (the higher kind, then the earlier way)
                    let keep_i = (ei.kind.rank(), std::cmp::Reverse(ei.way)) >= (ej.kind.rank(), std::cmp::Reverse(ej.way));
                    drop[if keep_i { j } else { i }] = true;
                }
            }
        }
    }
    let mut k = 0;
    g.edges.retain(|_| {
        k += 1;
        !drop[k - 1]
    });
}

/// Nodes no edge uses dropped, the rest numbered in order.
fn compact(g: &mut Graph) {
    let mut used = vec![false; g.nodes.len()];
    for e in &g.edges {
        used[e.a] = true;
        used[e.b] = true;
    }
    let mut map = vec![usize::MAX; g.nodes.len()];
    let mut nodes = Vec::new();
    for (i, n) in g.nodes.iter_mut().enumerate() {
        if used[i] {
            map[i] = nodes.len();
            let mut n = std::mem::take(n);
            n.osm.sort_unstable();
            n.osm.dedup();
            nodes.push(n);
        }
    }
    for e in &mut g.edges {
        e.a = map[e.a];
        e.b = map[e.b];
    }
    g.nodes = nodes;
}

/// Signals, crossings and mini roundabouts from the tagged OSM nodes a node was made of.
fn set_flags(g: &mut Graph, input: &Input) {
    let tagged: BTreeMap<i64, &crate::input::Point> = input.points.iter().map(|p| (p.id, p)).collect();
    let mut on_road = vec![false; g.nodes.len()];
    for e in g.edges.iter().filter(|e| e.kind.is_road()) {
        on_road[e.a] = true;
        on_road[e.b] = true;
    }
    for (i, n) in g.nodes.iter_mut().enumerate() {
        for id in &n.osm {
            let Some(p) = tagged.get(id) else { continue };
            match p.tag("highway") {
                "traffic_signals" => n.signals = true,
                "crossing" if on_road[i] => n.crossing = true,
                "mini_roundabout" => n.mini_roundabout = true,
                _ => {}
            }
        }
    }
}
