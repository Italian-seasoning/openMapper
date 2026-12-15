//! Junction controls and marked pedestrian crossings from OpenStreetMap.

use std::collections::HashMap;

use glam::DVec2;

use super::roads::RoadPlan;
use super::{Evidence, Options};

#[derive(Clone, Debug, Default)]
pub struct JunctionPlan {
    /// Where footways cross the roads near junctions (world).
    pub crossings: Vec<DVec2>,
    /// (Street, at end). Keep the association through node merges and trimming.
    pub approaches: std::collections::HashSet<(usize, bool)>,
    pub lights: std::collections::HashSet<usize>,
    pub midblock: HashMap<usize, Vec<DVec2>>,
    /// Where OSM maps a mini roundabout (a `highway=mini_roundabout` node) at a junction (world).
    pub minis: Vec<DVec2>,
}

/// How far from a junction's node OSM's crossing nodes are taken to be its own (m): they stand
/// on its approaches, before the stop line.
const REACH: f64 = 32.0;

/// The junctions' crossings.
pub fn plan(ev: &Evidence, opt: &Options, roads: &RoadPlan) -> JunctionPlan {
    let net = &roads.net;
    let mut out = JunctionPlan::default();
    let mut deg = vec![0; net.nodes.len()];
    for street in &net.streets {
        for n in street.ends {
            deg[n] += 1;
        }
    }
    let junctions: Vec<usize> = (0..net.nodes.len()).filter(|n| deg[*n] >= 3).collect();
    let nearest = |p: DVec2| junctions.iter().map(|n| (*n, (net.nodes[*n] - p).length())).filter(|(_, d)| *d < REACH).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(n, _)| n);
    for p in &ev.osm.points {
        if p.tag("highway") == "traffic_signals" && p.tag("crossing").is_empty() && p.tag("traffic_signals") != "crossing" {
            let q = ev.world(p.at);
            let old = roads.origins.iter().map(|&(n, p)| (n, q.distance(p))).filter(|(_, d)| *d < 18.0);
            if let Some((n, _)) = old.chain(nearest(q).map(|n| (n, net.nodes[n].distance(q))).filter(|(_, d)| *d < 18.0)).min_by(|a, b| a.1.total_cmp(&b.1)) {
                out.lights.insert(n);
            }
        }
        if p.tag("highway") == "mini_roundabout" {
            let q = ev.world(p.at);
            if let Some(n) = junctions.iter().find(|n| (net.nodes[**n] - q).length() < 3.0) {
                out.minis.push(net.nodes[*n]);
            }
        }
    }
    if opt.crossings {
        let mut pts = Vec::new();
        let mut excluded = Vec::new();
        let mut record = |at, crossing: &str, markings: &str| {
            if matches!(crossing, "no" | "informal" | "unmarked") || matches!(markings, "no" | "none") {
                excluded.push(at);
            } else {
                pts.push(at);
            }
        };
        for p in &ev.osm.points {
            if p.tag("highway") == "crossing" || (p.tag("highway") == "traffic_signals" && !p.tag("crossing").is_empty()) {
                record(ev.world(p.at), p.tag("crossing"), p.tag("crossing:markings"));
            }
        }
        // Crossing ways can be present even when the paths layer is disabled.
        for w in &ev.osm.ways {
            if !matches!(w.tag("bridge"), "" | "no") || !matches!(w.tag("tunnel"), "" | "no") {
                continue;
            }
            if w.tag("footway") == "crossing" || (w.tag("cycleway") == "crossing" && matches!(w.tag("foot"), "yes" | "designated")) {
                if let (Some(a), Some(b)) = (w.pts.first(), w.pts.last()) {
                    record((ev.world(*a) + ev.world(*b)) * 0.5, w.tag("crossing"), w.tag("crossing:markings"));
                }
            }
        }
        // Inferred footway intersections are hints for junction approaches.
        // Away from junctions require an explicit OSM crossing.
        let explicit = pts.len();
        pts.extend(net.crossings.iter().map(|c| c.1));
        let bounds: Vec<_> = net.streets.iter().map(|s| crate::street_model::bbox(&s.axis)).collect();
        let mut seen = Vec::<DVec2>::new();
        for (index, c) in pts.into_iter().enumerate() {
            if !ev.inside(c) || excluded.iter().chain(&seen).any(|p| p.distance(c) < 4.0) {
                continue;
            }
            seen.push(c);
            let closest = net.streets.iter().enumerate().filter_map(|(si, s)| {
                let radius = (s.width / 2.0 + 1.0).max(3.0);
                if crate::street_model::beyond(c, bounds[si], radius) {
                    return None;
                }
                let dist = crate::street_model::polyline_dist(c, &s.axis).0;
                (dist <= radius).then_some((si, dist))
            }).min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some((si, _)) = closest {
                let street = &net.streets[si];
                let approach = street.ends.iter().enumerate()
                    .map(|(i, &n)| (i, n, net.nodes[n].distance(c)))
                    .filter(|&(_, n, d)| deg[n] >= 3 && d < REACH)
                    .min_by(|a, b| a.2.total_cmp(&b.2));
                if let Some((end, _, _)) = approach {
                    out.approaches.insert((si, end == 1));
                } else if !street.ring && !net.rings.iter().any(|r| r.centre.distance(c) < r.radius + 15.0) {
                    if index < explicit {
                        out.midblock.entry(si).or_default().push(c);
                    }
                    continue;
                }
            }
            if nearest(c).is_some() || net.rings.iter().any(|r| r.centre.distance(c) < r.radius + 15.0) {
                out.crossings.push(c);
            }
        }
    }
    out
}

impl JunctionPlan {
    pub fn crossing_count(&self) -> usize {
        self.crossings.len() + self.midblock.values().map(Vec::len).sum::<usize>()
    }
}
