//! Stage A on the real OSM extracts (skipped without them): the graph is planar on each
//! level, clipped, its edges join their nodes, footways never split roads.

use openmapper_roadnet::geom::{self, V2};
use openmapper_roadnet::topo::{self, Graph};

fn graphs() -> Vec<(String, openmapper_roadnet::Input, Graph)> {
    openmapper_roadnet::fixture::names()
        .into_iter()
        .filter_map(|n| {
            let i = openmapper_roadnet::fixture::load(&n, 450.0)?;
            let g = topo::build(&i);
            Some((n, i, g))
        })
        .collect()
}

#[test]
fn graph_is_clean_on_every_extract() {
    for (name, input, g) in graphs() {
        let roads = g.edges.iter().filter(|e| e.kind.is_road()).count();
        let edge_nodes = g.nodes.iter().filter(|n| n.map_edge).count();
        let signals = g.nodes.iter().filter(|n| n.signals).count();
        eprintln!("{name}: {} nodes, {} edges ({roads} roads), {edge_nodes} at the map's edge, {signals} signals", g.nodes.len(), g.edges.len());
        assert!(roads > 50, "{name}");
        let clip = input.clip.grow(1e-6);
        for (i, e) in g.edges.iter().enumerate() {
            assert!(e.a < g.nodes.len() && e.b < g.nodes.len());
            assert!(e.a != e.b, "{name}: edge {i} is a loop");
            assert!(e.pts.len() >= 2);
            assert!((e.pts[0] - g.nodes[e.a].at).length() < 1e-6, "{name}: edge {i} starts off its node");
            assert!((e.pts[e.pts.len() - 1] - g.nodes[e.b].at).length() < 1e-6, "{name}: edge {i} ends off its node");
            assert!(e.pts.iter().all(|p| clip.contains(*p)), "{name}: edge {i} (way {}) leaves the clip", e.way);
            if e.kind.is_road() {
                assert!(geom::length(&e.pts) >= 0.5 - 1e-9, "{name}: road edge {i} too short");
            }
        }
        // no two road nodes closer than 1 m on one level
        let inc = g.incidence();
        let road_nodes: Vec<usize> = (0..g.nodes.len()).filter(|&n| inc[n].iter().any(|&e| g.edges[e].kind.is_road())).collect();
        let mut grid = geom::Grid::new(2.0);
        for &n in &road_nodes {
            grid.insert(n, geom::Bbox::of(&[g.nodes[n].at]));
        }
        let level = |n: usize| inc[n].iter().filter(|&&e| g.edges[e].kind.is_road()).map(|&e| (g.edges[e].layer, g.edges[e].bridge, g.edges[e].tunnel)).collect::<std::collections::BTreeSet<_>>();
        let mut close = 0;
        for &n in &road_nodes {
            for m in grid.query(geom::Bbox::of(&[g.nodes[n].at]).grow(1.0)) {
                if m > n && (g.nodes[m].at - g.nodes[n].at).length() < 0.99 && !level(n).is_disjoint(&level(m)) {
                    close += 1;
                }
            }
        }
        assert_eq!(close, 0, "{name}: road nodes closer than 1 m");
        // road edges at grade never cross without a node
        let mut seg_grid = geom::Grid::new(25.0);
        let mut segs: Vec<(usize, V2, V2)> = Vec::new();
        for (i, e) in g.edges.iter().enumerate().filter(|(_, e)| e.kind.is_road() && !e.bridge && !e.tunnel) {
            for w in e.pts.windows(2) {
                seg_grid.insert(segs.len(), geom::Bbox::of(w));
                segs.push((i, w[0], w[1]));
            }
        }
        let mut crossings = 0;
        for (k, &(i, a, b)) in segs.iter().enumerate() {
            for j in seg_grid.query(geom::Bbox::of(&[a, b])) {
                let (ej, c, d) = segs[j];
                if j <= k || ej == i || g.edges[i].layer != g.edges[ej].layer {
                    continue;
                }
                if let Some((t, u)) = geom::seg_cross(a, b, c, d) {
                    let x = a.lerp(b, t);
                    let at_node = [g.edges[i].a, g.edges[i].b, g.edges[ej].a, g.edges[ej].b].iter().any(|&n| (g.nodes[n].at - x).length() < 0.6);
                    if !at_node && t > 1e-6 && t < 1.0 - 1e-6 && u > 1e-6 && u < 1.0 - 1e-6 {
                        crossings += 1;
                        eprintln!("  crossing of ways {} and {} at {x:?}", g.edges[i].way, g.edges[ej].way);
                    }
                }
            }
        }
        assert_eq!(crossings, 0, "{name}: roads cross with no node");
    }
}

#[test]
fn deterministic() {
    if let Some(i) = openmapper_roadnet::fixture::load("moscow", 450.0) {
        let a = serde_json::to_string(&topo::build(&i)).unwrap();
        let b = serde_json::to_string(&topo::build(&i)).unwrap();
        assert_eq!(a, b);
    }
}
