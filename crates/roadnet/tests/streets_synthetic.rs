//! Stages A and B on small made-up inputs: each rule of the contract on its own case.

use openmapper_roadnet::geom::{self, Bbox, V2};
use openmapper_roadnet::input::{Input, Point, Tags, Way};
use openmapper_roadnet::streets::{self, Sidewalk};
use openmapper_roadnet::topo::{self, Kind};

fn tags(kv: &[(&str, &str)]) -> Tags {
    kv.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
}

/// A way through points, its nodes numbered from `first` (pass the same id to share a node).
fn way(id: i64, nodes: &[i64], pts: &[(f64, f64)], kv: &[(&str, &str)]) -> Way {
    Way { id, nodes: nodes.to_vec(), pts: pts.iter().map(|p| V2::new(p.0, p.1)).collect(), tags: tags(kv) }
}

fn input(ways: Vec<Way>) -> Input {
    Input { ways, clip: Bbox { min: V2::splat(-500.0), max: V2::splat(500.0) }, seed: 1, ..Default::default() }
}

#[test]
fn empty_and_broken_input_do_not_panic() {
    let g = topo::build(&Input::default());
    assert!(g.edges.is_empty());
    let _ = streets::build(&g, &Input::default());
    let bad = input(vec![
        way(1, &[1], &[(0.0, 0.0)], &[("highway", "residential")]),
        way(2, &[2, 3], &[(0.0, 0.0), (0.0, 0.0)], &[("highway", "residential")]),
        way(3, &[4, 5, 6], &[(0.0, 0.0), (f64::NAN, 1.0), (3.0, 3.0)], &[("highway", "primary")]),
        way(4, &[7, 8], &[(0.0, 0.0)], &[("highway", "primary")]),
        way(5, &[9, 10, 9], &[(10.0, 10.0), (20.0, 10.0), (10.0, 10.0)], &[("highway", "service")]),
    ]);
    let g = topo::build(&bad);
    let _ = streets::build(&g, &bad);
}

#[test]
fn clip_cuts_at_its_edge_and_footways_never_split_roads() {
    let mut i = input(vec![
        way(1, &[1, 2, 3], &[(-600.0, 0.0), (0.0, 0.0), (100.0, 0.0)], &[("highway", "residential")]),
        // a footway crossing the road at its node 2 and one touching it at 2 only
        way(2, &[10, 2, 11], &[(0.0, -20.0), (0.0, 0.0), (0.0, 20.0)], &[("highway", "footway"), ("footway", "crossing")]),
    ]);
    i.clip = Bbox { min: V2::splat(-100.0), max: V2::splat(100.0) };
    let g = topo::build(&i);
    let edge = g.nodes.iter().filter(|n| n.map_edge).count();
    assert_eq!(edge, 1);
    assert!(g.nodes.iter().any(|n| n.map_edge && (n.at - V2::new(-100.0, 0.0)).length() < 1e-6));
    let net = streets::build(&g, &i);
    assert_eq!(net.streets.len(), 1, "the footway splits the road");
    assert!((geom::length(&net.streets[0].axis) - 200.0).abs() < 1e-6);
    assert_eq!(net.paths.len(), 1);
    assert!(net.paths[0].crossing);
}

#[test]
fn roads_crossing_without_a_node_get_one_unless_bridged() {
    let i = input(vec![
        way(1, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)], &[("highway", "residential")]),
        way(2, &[3, 4], &[(0.0, -100.0), (0.0, 100.0)], &[("highway", "residential")]),
        way(3, &[5, 6], &[(50.0, -100.0), (50.0, 100.0)], &[("highway", "primary"), ("bridge", "yes"), ("layer", "1")]),
    ]);
    let g = topo::build(&i);
    let net = streets::build(&g, &i);
    let inc = net.incidence();
    assert_eq!(inc.iter().filter(|v| v.len() == 4).count(), 1, "one crossing made");
    assert_eq!(net.streets.len(), 5);
}

#[test]
fn near_nodes_merge_and_oneway_minus_one_is_turned() {
    let i = input(vec![
        way(1, &[1, 2], &[(0.0, 0.0), (100.0, 0.0)], &[("highway", "residential")]),
        // ends 0.6 m from way 1's end, drawn against its one-way sense
        way(2, &[3, 4], &[(100.0, 100.0), (100.4, 0.6)], &[("highway", "residential"), ("oneway", "-1"), ("sidewalk:left", "no"), ("sidewalk:right", "yes")]),
        way(3, &[5, 2], &[(200.0, 0.0), (100.0, 0.0)], &[("highway", "tertiary")]),
    ]);
    let g = topo::build(&i);
    let e = g.edges.iter().find(|e| e.way == 2).unwrap();
    assert!(e.oneway);
    assert!(e.pts[0].y < 1.0, "turned to run its one-way sense");
    assert_eq!(e.tag("sidewalk:left"), "yes");
    let net = streets::build(&g, &i);
    let inc = net.incidence();
    assert!(inc.iter().any(|v| v.len() == 3), "the three roads meet at one node");
    let s = net.streets.iter().find(|s| s.ways == vec![2]).unwrap();
    assert_eq!(s.sidewalk, [Sidewalk::Yes(None), Sidewalk::No]);
}

/// A divided avenue (two one-way carriageways 16 m apart) with a cross street over both and
/// a side road onto one, and a U-turn across the median.
#[test]
fn divided_road_is_one_street_cut_at_its_cross_streets() {
    let n = &[("highway", "primary"), ("oneway", "yes"), ("name", "Avenue"), ("lanes", "2")];
    let i = input(vec![
        // northbound at x = 8, southbound at x = -8
        way(1, &[1, 2, 3, 4], &[(8.0, -300.0), (8.0, 0.0), (8.0, 100.0), (8.0, 300.0)], n),
        way(2, &[5, 6, 7, 8], &[(-8.0, 300.0), (-8.0, 100.0), (-8.0, 0.0), (-8.0, -300.0)], n),
        // the cross street, its median piece between nodes 7 and 2
        way(3, &[20, 7, 2, 21], &[(-200.0, 0.0), (-8.0, 0.0), (8.0, 0.0), (200.0, 0.0)], &[("highway", "residential")]),
        // a side road onto the northbound carriageway only
        way(4, &[3, 22], &[(8.0, 100.0), (150.0, 100.0)], &[("highway", "residential")]),
        // a U-turn from the southbound into the northbound
        way(5, &[6, 3], &[(-8.0, 100.0), (8.0, 100.0)], &[("highway", "primary"), ("oneway", "yes")]),
    ]);
    let g = topo::build(&i);
    let net = streets::build(&g, &i);
    let div: Vec<&streets::Street> = net.streets.iter().filter(|s| s.divided.is_some()).collect();
    assert_eq!(div.len(), 3, "{:#?}", net.streets.iter().map(|s| (&s.ways, s.divided, s.from, s.to)).collect::<Vec<_>>());
    for s in &div {
        assert!((s.divided.unwrap() - 16.0).abs() < 0.5);
        assert!(s.axis.iter().all(|p| p.x.abs() < 0.5), "axis down the middle");
        assert_eq!(s.lanes, Some((2, 2)));
    }
    assert!(!net.streets.iter().any(|s| s.ways == vec![5]), "the U-turn is dropped");
    let inc = net.incidence();
    // the cross street: one node of four streets at the middle
    let cross = net.nodes.iter().position(|n| n.at.length() < 0.5).expect("a node on the axis at the cross street");
    assert_eq!(inc[cross].len(), 4);
    assert_eq!(net.nodes[cross].graph.len(), 2);
    assert!(net.streets.iter().filter(|s| s.ways.contains(&3)).count() == 2, "the cross street's median piece dropped");
    // the side road meets the axis
    let side = net.nodes.iter().position(|n| (n.at - V2::new(0.0, 100.0)).length() < 0.5).expect("a node on the axis at the side road");
    assert_eq!(inc[side].len(), 3);
}

#[test]
fn roundabout_is_a_ring_and_roads_run_to_its_centre() {
    let r = 20.0;
    let k = 24;
    let mut ids: Vec<i64> = (0..k).map(|i| 100 + i as i64).collect();
    ids.push(100);
    let pts: Vec<(f64, f64)> = (0..=k).map(|i| {
        let a = -(i as f64) / k as f64 * std::f64::consts::TAU;
        (r * a.cos(), r * a.sin())
    }).collect();
    let i = input(vec![
        way(1, &ids, &pts, &[("highway", "primary"), ("junction", "roundabout")]),
        way(2, &[100, 1], &[(r, 0.0), (200.0, 0.0)], &[("highway", "primary")]),
        way(3, &[106, 2], &[(0.0, r), (0.0, 200.0)], &[("highway", "residential")]),
        way(4, &[112, 3], &[(-r, 0.0), (-200.0, 0.0)], &[("highway", "primary")]),
    ]);
    let g = topo::build(&i);
    let net = streets::build(&g, &i);
    assert_eq!(net.rings.len(), 1);
    let ring = &net.rings[0];
    assert!(ring.centre.length() < 0.5 && (ring.radius - r).abs() < 0.5);
    let inc = net.incidence();
    assert_eq!(inc[ring.node].len(), 3);
    for &(s, at_end) in &inc[ring.node] {
        let st = &net.streets[s];
        let a = if at_end { st.axis.iter().rev().copied().collect::<Vec<_>>() } else { st.axis.clone() };
        assert!((a[0] - ring.centre).length() < 1e-6);
        // the last stretch runs straight out of the centre to the cut
        let cut = (a[1] - ring.centre).length();
        assert!(cut > r + 2.0 && cut < r + 8.0, "cut at {cut}");
    }
    assert!(net.streets.iter().filter(|s| s.ring == Some(0)).count() >= 3);
}

#[test]
fn sidewalk_drawn_apart_is_taken_into_its_street() {
    let i = input(vec![
        way(1, &[1, 2], &[(-100.0, 0.0), (100.0, 0.0)], &[("highway", "residential")]),
        way(2, &[3, 4], &[(-90.0, 7.0), (90.0, 7.0)], &[("highway", "footway"), ("footway", "sidewalk")]),
        way(3, &[5, 6], &[(-90.0, 40.0), (90.0, 40.0)], &[("highway", "footway")]),
    ]);
    let g = topo::build(&i);
    let net = streets::build(&g, &i);
    assert_eq!(net.paths.len(), 1, "the far footway stays a path");
    let s = &net.streets[0];
    // the footway is north: left of a street running east
    match s.sidewalk[0] {
        Sidewalk::Yes(Some(w)) => assert!((1.5..=5.0).contains(&w)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn stubs_and_service_alongside_are_dropped() {
    let i = input(vec![
        way(1, &[1, 2, 3], &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)], &[("highway", "secondary")]),
        way(2, &[2, 4], &[(0.0, 0.0), (0.0, 8.0)], &[("highway", "residential")]),
        way(3, &[2, 5], &[(0.0, 0.0), (0.0, -150.0)], &[("highway", "residential")]),
        // a lay-by along the secondary
        way(4, &[1, 6, 7, 3], &[(-100.0, 0.0), (-80.0, 6.0), (80.0, 6.0), (100.0, 0.0)], &[("highway", "service")]),
        // a lone parking piece
        way(5, &[8, 9], &[(200.0, 200.0), (220.0, 200.0)], &[("highway", "service")]),
    ]);
    let g = topo::build(&i);
    let net = streets::build(&g, &i);
    assert!(net.streets.iter().all(|s| s.kind != Kind::Service), "{:?}", net.streets.iter().map(|s| &s.ways).collect::<Vec<_>>());
    assert!(!net.streets.iter().any(|s| s.ways == vec![2]), "stub kept");
}

#[test]
fn slip_road_at_a_shallow_angle_is_a_merge() {
    let m = &[("highway", "motorway")];
    let i = input(vec![
        way(1, &[1, 2, 3], &[(0.0, -300.0), (0.0, 0.0), (0.0, 300.0)], m),
        way(2, &[2, 4, 5], &[(0.0, 0.0), (6.0, 60.0), (60.0, 250.0)], &[("highway", "motorway_link")]),
    ]);
    let g = topo::build(&i);
    let net = streets::build(&g, &i);
    assert_eq!(net.merges.len(), 1);
    let mg = net.merges[0];
    assert!(mg.diverge);
    assert!(net.streets[mg.ramp].link);
    assert!(net.streets[mg.main_in].axis[0].y < -100.0);
}

#[test]
fn signals_and_crossings_flag_nodes() {
    let mut i = input(vec![
        way(1, &[1, 2, 3], &[(-100.0, 0.0), (0.0, 0.0), (100.0, 0.0)], &[("highway", "primary")]),
        way(2, &[2, 4], &[(0.0, 0.0), (0.0, 100.0)], &[("highway", "residential")]),
    ]);
    i.points.push(Point { id: 2, at: V2::ZERO, tags: tags(&[("highway", "traffic_signals")]) });
    let g = topo::build(&i);
    assert_eq!(g.nodes.iter().filter(|n| n.signals).count(), 1);
    let net = streets::build(&g, &i);
    assert_eq!(net.nodes.iter().filter(|n| n.signals).count(), 1);
}
