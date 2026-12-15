//! Finds the ways a new signal route can take over the rails: from the track a signal stands
//! beside, in the way it faces, along the rail lanes (every rail `[path]` of the splines and
//! of the switch objects, a switch giving one lane for each of its paths, linked by their
//! ends as openOMSI links them: `timetable::network`) to the next signals, a chosen signal or
//! a chosen track piece. Where switches branch it gives several ways, shortest first, each
//! piece at most once in a way; an overlap runs a way on past its target signal.
//!
//! A route starts where the signal stands as OMSI 2's routes do: on the piece beside the
//! signal when the signal stands in its first half, else on the pieces after it; a way to a
//! signal ends with the piece that signal stands beside.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

use glam::DVec2;

use crate::roads;
use crate::timetable::network::{Lane, Network, PathKey};

/// How far a signal may stand from its track (m).
pub const REACH: f64 = 6.0;
/// How far a signal may turn from its track and still stand for it (degrees).
const TURN: f64 = 60.0;
/// A signal on the left of its track counts as standing this much further off (m).
const LEFT: f64 = 2.0;
/// A lower path of a switch wins between ways of one length (OMSI 2's routes take path 0
/// of a switch before path 1).
const PATH_TIE: f64 = 1e-4;

/// A signal: its IDCode, where it stands and the way the trains it stands for run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SignalAt {
    pub id: i64,
    pub at: DVec2,
    pub heading: f64,
}

/// Where a way ends.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// At the first of these signals each branch meets, facing the same way.
    Next(Vec<SignalAt>),
    /// At this signal.
    Signal(SignalAt),
    /// With this track piece.
    Track(PathKey),
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Pieces run on past the target signal.
    pub overlap: usize,
    pub max_ways: usize,
    /// No way longer than this (m) or with more pieces.
    pub max_length: f64,
    pub max_pieces: usize,
    /// Pieces looked at before the search gives up.
    pub max_steps: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options { overlap: 0, max_ways: 8, max_length: 5000.0, max_pieces: 400, max_steps: 200_000 }
    }
}

/// One way a route can take: its lanes in the way of travel.
#[derive(Debug, Clone, PartialEq)]
pub struct Way {
    pub lanes: Vec<usize>,
    /// How many of the last lanes are the overlap.
    pub overlap: usize,
    /// Up to the target, without the overlap (m).
    pub length: f64,
    /// The signal it ends at (None: a track piece).
    pub end_signal: Option<i64>,
}

impl Way {
    /// Its pieces as a route names them: (IDCode, path).
    pub fn pieces(&self, net: &Network) -> Vec<(i64, i64)> {
        self.lanes.iter().map(|&l| (net.lanes[l].key.id, net.lanes[l].key.path as i64)).collect()
    }
}

/// Why no way was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// No rail beside the signal in the way it faces.
    NoTrack,
    /// The target signal has no rail beside it.
    TargetNoTrack,
    /// No rail leads there.
    NoWay,
    /// None within the length or the pieces allowed.
    TooFar,
}

#[derive(Debug, Clone, Default)]
pub struct Search {
    pub ways: Vec<Way>,
    pub problem: Option<Problem>,
    /// The lane the signal stands beside.
    pub signal_track: Option<usize>,
    /// The search stopped with ways still to be found.
    pub more: bool,
}

fn is_rail(l: &Lane) -> bool {
    l.rail && !l.against
}

/// The heading a lane runs in at a distance along it.
fn heading_at(l: &Lane, s: f64) -> f64 {
    let a = l.point_at((s - 0.5).max(0.0));
    let b = l.point_at((s + 0.5).min(l.length()));
    roads::heading_of((b - a).truncate())
}

/// The rail lane a signal stands beside in its way of travel: the nearest within `REACH`
/// running its way, one with the signal on its right before one on its left. (lane, how far
/// along it the signal stands).
pub fn track_at(net: &Network, s: &SignalAt) -> Option<(usize, f64)> {
    let mut best: Option<(f64, usize, f64)> = None;
    for (i, l) in net.lanes.iter().enumerate().filter(|(_, l)| is_rail(l)) {
        let (along, d, right) = l.project(s.at);
        if d > REACH || roads::signed_deg(heading_at(l, along) - s.heading).abs() > TURN {
            continue;
        }
        let score = d + if right { 0.0 } else { LEFT };
        if best.map(|b| score < b.0 - 1e-9).unwrap_or(true) {
            best = Some((score, i, along));
        }
    }
    best.map(|b| (b.1, b.2))
}

/// The rail lane whose line passes nearest a point within `reach` (a click on a track).
pub fn nearest_track(net: &Network, p: DVec2, reach: f64) -> Option<usize> {
    net.lanes.iter().enumerate().filter(|(_, l)| is_rail(l)).map(|(i, l)| (i, l.project(p).1)).filter(|(_, d)| *d <= reach).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// A way being searched: its last lane, cost so far and the step before it.
struct Step {
    lane: usize,
    before: Option<usize>,
    cost: f64,
    depth: usize,
}

/// The heap's entry (cost, step): the cheapest first, the earlier between equal ones.
struct Queued(f64, usize);

impl PartialEq for Queued {
    fn eq(&self, o: &Self) -> bool {
        self.cmp(o) == Ordering::Equal
    }
}
impl Eq for Queued {}
impl PartialOrd for Queued {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}
impl Ord for Queued {
    fn cmp(&self, o: &Self) -> Ordering {
        o.0.total_cmp(&self.0).then(o.1.cmp(&self.1))
    }
}

fn lane_cost(net: &Network, l: usize) -> f64 {
    net.lanes[l].length() + net.lanes[l].key.path as f64 * PATH_TIE
}

/// The ways from signal `signal` to `target`, shortest first.
pub fn find(net: &Network, signal: &SignalAt, target: &Target, opts: &Options) -> Search {
    let mut search = Search::default();
    let Some((carrier, along)) = track_at(net, signal) else {
        search.problem = Some(Problem::NoTrack);
        return search;
    };
    search.signal_track = Some(carrier);
    let starts: Vec<usize> = if along <= net.lanes[carrier].length() / 2.0 { vec![carrier] } else { net.lanes[carrier].next.iter().copied().filter(|&n| is_rail(&net.lanes[n])).collect() };
    if starts.is_empty() {
        search.problem = Some(Problem::NoWay);
        return search;
    }
    // the lanes a way ends with, and the signal it ends at
    let mut goals: HashMap<usize, Option<i64>> = HashMap::new();
    let overlap = match target {
        Target::Track(key) => {
            for (i, _) in net.lanes.iter().enumerate().filter(|(_, l)| is_rail(l) && l.key == *key) {
                goals.insert(i, None);
            }
            if goals.is_empty() {
                search.problem = Some(Problem::TargetNoTrack);
                return search;
            }
            0
        }
        Target::Signal(s) => {
            let Some((t, _)) = track_at(net, s) else {
                search.problem = Some(Problem::TargetNoTrack);
                return search;
            };
            goals.insert(t, Some(s.id));
            opts.overlap
        }
        Target::Next(list) => {
            for s in list.iter().filter(|s| s.id != signal.id) {
                let Some((t, a)) = track_at(net, s) else { continue };
                // (a signal beside the signal's own piece counts only ahead of it; one at the
                // same place, a distant signal on the same post, does not)
                if (t == carrier && a <= along + 1.0) || goals.contains_key(&t) {
                    continue;
                }
                goals.insert(t, Some(s.id));
            }
            opts.overlap
        }
    };
    let mut steps: Vec<Step> = Vec::new();
    let mut heap = BinaryHeap::new();
    for &l in &starts {
        heap.push(Queued(lane_cost(net, l), steps.len()));
        steps.push(Step { lane: l, before: None, cost: lane_cost(net, l), depth: 1 });
    }
    let mut visits: HashMap<usize, usize> = HashMap::new();
    let mut looked = 0;
    let mut cut = false;
    let max_ways = opts.max_ways.max(1);
    let has = |steps: &Vec<Step>, mut at: Option<usize>, key: PathKey| {
        while let Some(i) = at {
            if net.lanes[steps[i].lane].key == key {
                return true;
            }
            at = steps[i].before;
        }
        false
    };
    while let Some(Queued(_, si)) = heap.pop() {
        looked += 1;
        if looked > opts.max_steps {
            search.more = true;
            break;
        }
        let lane = steps[si].lane;
        let seen = visits.entry(lane).or_insert(0);
        if *seen >= max_ways {
            continue;
        }
        *seen += 1;
        if let Some(end) = goals.get(&lane) {
            let mut lanes = Vec::new();
            let mut at = Some(si);
            while let Some(i) = at {
                lanes.push(steps[i].lane);
                at = steps[i].before;
            }
            lanes.reverse();
            let length = lanes.iter().map(|&l| net.lanes[l].length()).sum();
            let mut way = Way { lanes, overlap: 0, length, end_signal: *end };
            run_on(net, &mut way, overlap);
            search.ways.push(way);
            if search.ways.len() >= max_ways {
                search.more = !heap.is_empty();
                break;
            }
            continue;
        }
        for &n in &net.lanes[lane].next {
            if !is_rail(&net.lanes[n]) || has(&steps, Some(si), net.lanes[n].key) {
                continue;
            }
            let cost = steps[si].cost + lane_cost(net, n);
            if cost > opts.max_length || steps[si].depth + 1 > opts.max_pieces {
                cut = true;
                continue;
            }
            heap.push(Queued(cost, steps.len()));
            steps.push(Step { lane: n, before: Some(si), cost, depth: steps[si].depth + 1 });
        }
    }
    if search.ways.is_empty() && search.problem.is_none() {
        search.problem = Some(if cut || search.more { Problem::TooFar } else { Problem::NoWay });
    }
    search
}

/// Run a way on over `pieces` more: the only piece after it, or at a switch the shorter one
/// (a lower path first), never one the way has; fewer where the track ends.
fn run_on(net: &Network, way: &mut Way, pieces: usize) {
    for _ in 0..pieces {
        let Some(&last) = way.lanes.last() else { return };
        let best = net.lanes[last].next.iter().copied().filter(|&n| is_rail(&net.lanes[n]) && !way.lanes.iter().any(|&l| net.lanes[l].key == net.lanes[n].key)).min_by(|&a, &b| lane_cost(net, a).total_cmp(&lane_cost(net, b)));
        let Some(n) = best else { return };
        way.lanes.push(n);
        way.overlap += 1;
    }
}

/// A switch a way passes: the object (tile, IDCode), the path taken, whether it is the
/// branch that turns off.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SwitchPass {
    pub key: PathKey,
    pub turns_off: bool,
    /// Where the switch's piece starts (world).
    pub at: DVec2,
}

/// The switches among a way's lanes: object pieces whose object has more than one rail path.
pub fn switches(net: &Network, lanes: &[usize]) -> Vec<SwitchPass> {
    let mut paths: HashMap<(crate::doc::TileKey, i64), Vec<usize>> = HashMap::new();
    for l in net.lanes.iter().filter(|l| l.rail && !l.spline) {
        let v = paths.entry((l.key.tile, l.key.id)).or_default();
        if !v.contains(&l.key.path) {
            v.push(l.key.path);
        }
    }
    let mut out = Vec::new();
    for &i in lanes {
        let l = &net.lanes[i];
        if l.spline || paths.get(&(l.key.tile, l.key.id)).map(|v| v.len() < 2).unwrap_or(true) {
            continue;
        }
        let turn = roads::signed_deg(heading_at(l, l.length()) - heading_at(l, 0.0)).abs();
        out.push(SwitchPass { key: l.key, turns_off: turn > 1.5, at: l.pts[0].truncate() });
    }
    out
}

/// The lanes of a route's pieces (IDCode, path), in its order, both ways of a piece when the
/// route does not tell which (a piece that is the first or alone).
pub fn lanes_of(net: &Network, pieces: &[(i64, i64)]) -> Vec<usize> {
    let mut by: HashMap<(i64, usize), Vec<usize>> = HashMap::new();
    for (i, l) in net.lanes.iter().enumerate().filter(|(_, l)| is_rail(l)) {
        by.entry((l.key.id, l.key.path)).or_default().push(i);
    }
    let mut out: Vec<usize> = Vec::new();
    for (k, &(id, path)) in pieces.iter().enumerate() {
        let Some(list) = by.get(&(id, path.max(0) as usize)) else { continue };
        // (the way that runs on into the next piece, or from the last one)
        let next = pieces.get(k + 1).and_then(|p| by.get(&(p.0, p.1.max(0) as usize)));
        let pick = list.iter().copied().find(|&l| next.map(|n| net.lanes[l].next.iter().any(|x| n.contains(x))).unwrap_or(false)).or_else(|| list.iter().copied().find(|&l| out.last().map(|&p| net.lanes[p].next.contains(&l)).unwrap_or(false)));
        match pick {
            Some(l) => out.push(l),
            None => out.extend(list.iter().copied()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::DVec3;

    /// A track north from (0, 0) to (0, 100), a switch at its end (path 0 straight on, path 1
    /// off to the right on a 190 m curve, 27 m long), a track on from each heel and one more
    /// after the straight one.
    fn network() -> Network {
        let mut net = Network::default();
        let line = |a: DVec2, h: f64, len: f64| -> Vec<DVec3> { (0..=20).map(|i| (a + roads::dir(h) * len * i as f64 / 20.0).extend(0.0)).collect() };
        let key = |id: i64, path: usize| PathKey { tile: (0, 0), id, path };
        net.add(key(1, 0), line(DVec2::ZERO, 0.0, 100.0), 100.0, 0, 2, (true, true));
        net.add(key(2, 0), line(DVec2::new(0.0, 100.0), 0.0, 27.0), 27.0, 1, 2, (false, true));
        let r = 190.0;
        let arc: Vec<DVec3> = (0..=20).map(|i| {
            let t = 27.0 / r * i as f64 / 20.0;
            DVec3::new(r - r * t.cos(), 100.0 + r * t.sin(), 0.0)
        }).collect();
        let (heel, h) = (arc[20].truncate(), (27.0f64 / r).to_degrees());
        net.add(key(2, 1), arc, 27.0, 2, 2, (false, true));
        net.add(key(3, 0), line(DVec2::new(0.0, 127.0), 0.0, 100.0), 100.0, 3, 2, (true, true));
        net.add(key(4, 0), line(heel, h, 100.0), 100.0, 4, 2, (true, true));
        net.add(key(5, 0), line(DVec2::new(0.0, 227.0), 0.0, 60.0), 60.0, 5, 2, (true, true));
        net.link();
        net
    }

    /// Signals: 10 at the start, 11 beside the straight track, 12 beside the branch.
    fn signals() -> (SignalAt, SignalAt, SignalAt) {
        let h = (27.0f64 / 190.0).to_degrees();
        let heel = DVec2::new(190.0 - 190.0 * (27.0f64 / 190.0).cos(), 100.0 + 190.0 * (27.0f64 / 190.0).sin());
        let on_branch = heel + roads::dir(h) * 50.0 + roads::right(h) * 2.5;
        (SignalAt { id: 10, at: DVec2::new(2.5, 20.0), heading: 0.0 }, SignalAt { id: 11, at: DVec2::new(2.5, 180.0), heading: 0.0 }, SignalAt { id: 12, at: on_branch, heading: h })
    }

    #[test]
    fn the_next_signals_are_found_through_each_branch_of_a_switch() {
        let net = network();
        let (start, a, b) = signals();
        let s = find(&net, &start, &Target::Next(vec![start, a, b]), &Options::default());
        assert!(s.problem.is_none(), "{s:?}");
        assert_eq!(s.ways.len(), 2, "{:?}", s.ways);
        // (the straight way first: a lower path of the switch between ways of one length)
        assert_eq!(s.ways[0].pieces(&net), vec![(1, 0), (2, 0), (3, 0)]);
        assert_eq!(s.ways[0].end_signal, Some(11));
        assert_eq!(s.ways[1].pieces(&net), vec![(1, 0), (2, 1), (4, 0)]);
        assert_eq!(s.ways[1].end_signal, Some(12));
        // the switch each passes, and which way
        let sw = switches(&net, &s.ways[0].lanes);
        assert_eq!(sw.len(), 1);
        assert_eq!((sw[0].key.id, sw[0].key.path, sw[0].turns_off), (2, 0, false));
        let sw = switches(&net, &s.ways[1].lanes);
        assert_eq!((sw[0].key.id, sw[0].key.path, sw[0].turns_off), (2, 1, true));
    }

    #[test]
    fn a_way_to_a_signal_runs_on_by_its_overlap() {
        let net = network();
        let (start, a, _) = signals();
        let s = find(&net, &start, &Target::Signal(a), &Options { overlap: 2, ..Default::default() });
        assert_eq!(s.ways.len(), 1, "{s:?}");
        // (one piece after the target, then the track ends)
        assert_eq!(s.ways[0].pieces(&net), vec![(1, 0), (2, 0), (3, 0), (5, 0)]);
        assert_eq!(s.ways[0].overlap, 1);
        assert!((s.ways[0].length - 227.0).abs() < 0.5, "{}", s.ways[0].length);
    }

    #[test]
    fn a_way_to_a_track_piece_takes_the_branch_it_lies_on() {
        let net = network();
        let (start, _, _) = signals();
        let s = find(&net, &start, &Target::Track(PathKey { tile: (0, 0), id: 4, path: 0 }), &Options { overlap: 3, ..Default::default() });
        assert_eq!(s.ways.len(), 1, "{s:?}");
        assert_eq!(s.ways[0].pieces(&net), vec![(1, 0), (2, 1), (4, 0)]);
        assert_eq!(s.ways[0].overlap, 0);
    }

    #[test]
    fn a_signal_past_the_middle_of_its_piece_starts_on_the_next() {
        let net = network();
        let (_, a, _) = signals();
        let late = SignalAt { id: 9, at: DVec2::new(2.5, 80.0), heading: 0.0 };
        let s = find(&net, &late, &Target::Signal(a), &Options::default());
        assert_eq!(s.ways[0].pieces(&net), vec![(2, 0), (3, 0)]);
    }

    #[test]
    fn no_way_is_told_why() {
        let net = network();
        let (start, a, _) = signals();
        let lost = SignalAt { id: 9, at: DVec2::new(50.0, 50.0), heading: 0.0 };
        assert_eq!(find(&net, &lost, &Target::Signal(a), &Options::default()).problem, Some(Problem::NoTrack));
        // (facing the other way, the trains it stands for run south: none reaches 11)
        let back = SignalAt { heading: 180.0, at: DVec2::new(-2.5, 20.0), ..start };
        assert_eq!(find(&net, &back, &Target::Signal(a), &Options::default()).problem, Some(Problem::NoWay));
        assert_eq!(find(&net, &start, &Target::Signal(lost), &Options::default()).problem, Some(Problem::TargetNoTrack));
        assert_eq!(find(&net, &start, &Target::Signal(a), &Options { max_length: 150.0, ..Default::default() }).problem, Some(Problem::TooFar));
    }

    #[test]
    fn a_route_s_pieces_are_drawn_along_its_way() {
        let net = network();
        let lanes = lanes_of(&net, &[(1, 0), (2, 1), (4, 0)]);
        assert_eq!(lanes.len(), 3);
        assert!(lanes.windows(2).all(|w| net.lanes[w[0]].next.contains(&w[1])), "{lanes:?}");
        assert_eq!(switches(&net, &lanes).len(), 1);
    }
}
