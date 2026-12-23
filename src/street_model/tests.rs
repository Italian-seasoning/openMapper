use super::*;

fn way(id: i64, tags: &[(&str, &str)], pts: &[(f64, f64)], nodes: &[i64]) -> RawWay {
    RawWay { id, tags: tags.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), nodes: nodes.to_vec(), pts: pts.iter().map(|p| DVec2::new(p.0, p.1)).collect() }
}

#[test]
fn a_noisy_straight_street_is_one_smooth_line() {
    // OSM nodes zig-zagging ±0.8 m around a straight line every 7 m
    let pts: Vec<DVec2> = (0..30).map(|i| DVec2::new(i as f64 * 7.0, if i % 2 == 0 { 0.8 } else { -0.8 })).collect();
    let s = fit(&pts, 1);
    assert!(max_break(&s) < 0.01 && max_gap(&s) < 0.01, "{s:?}");
    // no wobble: the curvature changes sign at most a couple of times
    let signs: Vec<f64> = s.iter().filter(|x| x.radius != 0.0).map(|x| x.radius.signum()).collect();
    let flips = signs.windows(2).filter(|w| w[0] != w[1]).count();
    assert!(flips <= 2, "{flips} flips: {s:?}");
}

#[test]
fn a_corner_gets_at_least_the_class_radius_when_its_legs_allow() {
    let pts = [DVec2::new(0.0, 0.0), DVec2::new(0.0, 80.0), DVec2::new(80.0, 80.0)];
    let s = fit(&pts, 1);
    assert!(max_break(&s) < 0.01);
    let arc = s.iter().find(|x| x.radius != 0.0).expect("an arc");
    assert!(arc.radius.abs() >= 15.0 - 1e-6, "{arc:?}");
    // a short-legged yard corner is still rounded, never left sharp
    let pts = [DVec2::new(0.0, 0.0), DVec2::new(0.0, 7.0), DVec2::new(9.0, 7.0), DVec2::new(9.0, 30.0)];
    let s = fit(&pts, 2);
    assert!(max_break(&s) < 0.01, "{s:?}");
}

#[test]
fn two_one_way_ways_make_one_divided_street_and_sidewalks_are_absorbed() {
    let ways = vec![
        way(1, &[("highway", "secondary"), ("oneway", "yes"), ("name", "A")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "secondary"), ("oneway", "yes"), ("name", "A")], &[(200.0, 12.0), (0.0, 12.0)], &[3, 4]),
        way(3, &[("highway", "footway")], &[(0.0, 17.5), (200.0, 17.5)], &[5, 6]),
        way(4, &[("highway", "footway")], &[(100.0, -40.0), (100.0, 60.0)], &[7, 8]),
    ];
    let net = network(&ways);
    assert_eq!(net.streets.len(), 1, "{:?}", net.streets);
    let s = &net.streets[0];
    assert!(!s.oneway && (s.median - 12.0).abs() < 0.5, "{s:?}");
    assert!(s.axis.iter().all(|p| (p.y - 6.0).abs() < 0.5));
    assert_eq!(net.sidewalks.len(), 1);
    // the footway across the street: two paths ending at the corridor's edge, and a crossing
    assert_eq!(net.paths.len(), 2, "{:?}", net.paths);
    let c = net.corridor(0);
    assert!(net.paths.iter().flatten().all(|p| (p.y - 6.0).abs() >= c - 1.01), "{c} {:?}", net.paths);
    assert_eq!(net.crossings.len(), 1);
}

#[test]
fn a_divided_road_whose_cross_streets_are_left_out_is_paired_between_where_they_met_and_made_one() {
    // (the carriageways end far apart: whole, they are no pair)
    let uneven = vec![
        way(1, &[("highway", "primary"), ("oneway", "yes")], &[(0.0, 0.0), (100.0, 0.0), (300.0, 0.0)], &[1, 2, 3]),
        way(2, &[("highway", "primary"), ("oneway", "yes")], &[(200.0, 12.0), (100.0, 12.0), (0.0, 12.0)], &[4, 5, 6]),
    ];
    assert!(network(&uneven).streets.iter().all(|s| s.median == 0.0));
    let cut: HashSet<i64> = [2, 5].into_iter().collect();
    let net = network_cut(&uneven, &cut);
    assert!(net.streets.iter().any(|s| s.median > 10.0 && s.axis.iter().all(|p| p.x <= 100.5)), "{:?}", net.streets);
    // (ending across: paired piece by piece, and the pieces made one street again)
    let even = vec![
        way(1, &[("highway", "primary"), ("oneway", "yes")], &[(0.0, 0.0), (100.0, 0.0), (200.0, 0.0)], &[1, 2, 3]),
        way(2, &[("highway", "primary"), ("oneway", "yes")], &[(200.0, 12.0), (100.0, 12.0), (0.0, 12.0)], &[4, 5, 6]),
    ];
    let net = network_cut(&even, &cut);
    assert_eq!(net.streets.len(), 1, "{:?}", net.streets);
    assert!((net.streets[0].median - 12.0).abs() < 0.5);
}

/// A divided main road, its eastbound carriageway joined by a slip road from the south at
/// x = 200 (and its westbound one not).
fn merge_ways() -> Vec<RawWay> {
    vec![
        way(1, &[("highway", "primary"), ("oneway", "yes")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "primary"), ("oneway", "yes")], &[(200.0, 0.0), (400.0, 0.0)], &[2, 3]),
        way(3, &[("highway", "primary"), ("oneway", "yes")], &[(400.0, 15.0), (0.0, 15.0)], &[4, 5]),
        way(4, &[("highway", "primary_link"), ("oneway", "yes")], &[(20.0, -90.0), (90.0, -50.0), (150.0, -15.0), (200.0, 0.0)], &[6, 7, 8, 2]),
    ]
}

#[test]
fn a_slip_road_joining_one_carriageway_makes_a_merge_and_no_divided_street() {
    let net = network(&merge_ways());
    // (the carriageway it joins is cut there, the other is not: no halves of one street)
    assert!(net.streets.iter().all(|s| s.median == 0.0 && s.oneway), "{:?}", net.streets.iter().map(|s| (s.median, s.oneway, s.ends)).collect::<Vec<_>>());
    let n = net.nodes.iter().position(|p| (*p - DVec2::new(200.0, 0.0)).length() < 0.1).unwrap();
    assert_eq!(net.degree(n), 3);
    assert_eq!(net.merges.len(), 1, "{:?}", net.merges);
    let m = net.merges[0];
    assert!(m.node == n && !m.diverge && m.right, "{m:?}");
    assert!(net.streets[m.ramp].link && !net.streets[m.main_in].link && !net.streets[m.main_out].link);
    assert_eq!(net.streets[m.main_in].ends[1], n);
    assert_eq!(net.streets[m.main_out].ends[0], n);
    // (every free end is a far end of the area, none inside another road)
    for (k, p) in net.nodes.iter().enumerate() {
        if net.degree(k) == 1 {
            assert!(p.x < 1.0 || p.x > 399.0 || p.y < -80.0, "free end at {p:?}");
        }
    }
}

#[test]
fn a_slip_road_is_not_squared_to_the_road_it_joins() {
    let net = network(&merge_ways());
    let m = net.merges[0];
    // (it still comes in at its own shallow angle)
    let d = net.way_at(m.ramp, true, 15.0);
    assert!(d.dot(DVec2::X) > 45f64.to_radians().cos(), "{d:?}");
}

#[test]
fn a_divided_street_with_a_side_road_on_one_side_only_is_still_one_divided_street() {
    // (two carriageways 15 m apart, a side road joining the eastbound one only: a four-lane
    // road with a right turn in and out, not two roads)
    let mut ways = merge_ways();
    ways[3] = way(4, &[("highway", "residential")], &[(200.0, -60.0), (200.0, 0.0)], &[6, 2]);
    let net = network(&ways);
    assert!(net.merges.is_empty());
    let div: Vec<&Street> = net.streets.iter().filter(|s| s.median > 0.0).collect();
    assert_eq!(div.len(), 2, "{:?}", net.streets.iter().map(|s| (s.median, s.oneway, s.ends)).collect::<Vec<_>>());
    assert!(div.iter().all(|s| !s.oneway && (s.median - 15.0).abs() < 1.0));
    // (the side road meets it at its middle line, where the two pieces join)
    let mid = net.nodes.iter().position(|p| (*p - DVec2::new(200.0, 7.5)).length() < 1.0).expect("a node on the middle line");
    assert_eq!(net.degree(mid), 3);
    assert!(net.streets.iter().filter(|s| s.median == 0.0).all(|s| s.class == 1), "only the side road is left undivided");
    // but one meeting both carriageways at their ends is one divided street
    let ways = vec![
        way(1, &[("highway", "primary"), ("oneway", "yes")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(3, &[("highway", "primary"), ("oneway", "yes")], &[(200.0, 15.0), (0.0, 15.0)], &[4, 5]),
        way(5, &[("highway", "residential")], &[(200.0, -60.0), (200.0, 0.0), (200.0, 15.0), (200.0, 80.0)], &[6, 2, 4, 7]),
    ];
    let net = network(&ways);
    let div: Vec<&Street> = net.streets.iter().filter(|s| s.median > 0.0).collect();
    assert_eq!(div.len(), 1, "{:?}", net.streets.iter().map(|s| (s.median, s.ends)).collect::<Vec<_>>());
    // (its end is the crossing street's node, and the street's stretch over the median is gone)
    let e = div[0].ends.iter().map(|e| net.nodes[*e]).find(|p| p.x > 100.0).unwrap();
    assert!((e - DVec2::new(200.0, 7.5)).length() < 0.5, "{e:?}");
    let x = net.nodes.iter().position(|p| (*p - e).length() < 0.01).unwrap();
    assert_eq!(net.degree(x), 3, "{:?}", net.streets.iter().map(|s| (s.class, s.ends)).collect::<Vec<_>>());
}

#[test]
fn a_street_split_into_ways_is_one_street_and_a_t_junction_has_degree_three() {
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)], &[1, 2, 3]),
        way(2, &[("highway", "residential")], &[(100.0, 0.0), (150.0, 0.0)], &[3, 4]),
        way(3, &[("highway", "service")], &[(50.0, 0.0), (50.0, 40.0)], &[2, 5]),
    ];
    let net = network(&ways);
    assert_eq!(net.streets.iter().filter(|s| s.class == 1).count(), 2, "split at the T node only");
    let t = net.nodes.iter().position(|p| (*p - DVec2::new(50.0, 0.0)).length() < 0.1).unwrap();
    assert_eq!(net.degree(t), 3);
}

#[test]
fn a_footbridge_and_its_stairs_are_not_laid_on_the_ground() {
    let ways = vec![
        way(1, &[("highway", "footway"), ("bridge", "yes"), ("layer", "1")], &[(0.0, 0.0), (120.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "steps"), ("layer", "1")], &[(0.0, 20.0), (0.0, 0.0)], &[3, 1]),
        way(3, &[("highway", "footway")], &[(0.0, 60.0), (0.0, 20.0)], &[4, 3]),
    ];
    let net = network(&ways);
    assert!(net.paths.iter().all(|p| p.iter().all(|q| q.y > 10.0)), "{:?}", net.paths);
}

#[test]
fn carriageways_crossing_without_a_node_get_one_and_bridges_do_not() {
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "service")], &[(100.0, -60.0), (100.0, 60.0)], &[3, 4]),
    ];
    let net = network(&ways);
    let x = net.nodes.iter().position(|p| (*p - DVec2::new(100.0, 0.0)).length() < 0.5).expect("a node at the crossing");
    assert_eq!(net.degree(x), 4);
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "service"), ("bridge", "yes"), ("layer", "1")], &[(100.0, -60.0), (100.0, 60.0)], &[3, 4]),
    ];
    let net = network(&ways);
    assert!(net.nodes.iter().all(|p| (*p - DVec2::new(100.0, 0.0)).length() > 0.5), "a bridge passes over");
    // (and is a road all the same, laid on its own level)
    assert!(net.streets.iter().any(|s| s.class == 2 && s.axis.iter().all(|q| (q.x - 100.0).abs() < 0.5)), "{:?}", net.streets);
    // a drive in a tunnel under a building is no road of the map
    let ways = vec![way(2, &[("highway", "service"), ("tunnel", "building_passage")], &[(100.0, -60.0), (100.0, 60.0)], &[3, 4])];
    assert!(network(&ways).streets.is_empty());
    // a drive drawn as a figure of eight: one node where it crosses itself
    let ways = vec![way(1, &[("highway", "service")], &[(0.0, 0.0), (40.0, 40.0), (40.0, 0.0), (0.0, 40.0), (0.0, 80.0)], &[1, 2, 3, 4, 5])];
    let net = network(&ways);
    let x = net.nodes.iter().position(|p| (*p - DVec2::new(20.0, 20.0)).length() < 0.5).expect("a node where it crosses itself");
    assert_eq!(net.degree(x), 4, "{:?}", net.streets.iter().map(|s| s.ends).collect::<Vec<_>>());
}

#[test]
fn two_roads_leaving_a_node_at_a_sharp_angle_fork_after_a_common_trunk() {
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "service")], &[(100.0, 0.0), (95.0, 60.0)], &[3, 4]),
        way(3, &[("highway", "service")], &[(100.0, 0.0), (110.0, 60.0)], &[3, 5]),
    ];
    let ways = { let mut w = ways; w[1].nodes[0] = 6; w[2].nodes[0] = 6; w[0].nodes = vec![1, 6, 2]; w[0].pts.insert(1, DVec2::new(100.0, 0.0)); w };
    let net = network(&ways);
    // the two service roads no longer start at the street's node: a trunk takes them there
    let n0 = net.nodes.iter().position(|p| (*p - DVec2::new(100.0, 0.0)).length() < 0.5).unwrap();
    assert_eq!(net.degree(n0), 3, "{:?}", net.streets.iter().map(|s| (s.class, s.ends)).collect::<Vec<_>>());
    let fork = net.nodes.iter().enumerate().find(|(k, p)| *k != n0 && p.y > 5.0 && p.y < 50.0 && net.degree(*k) == 3);
    assert!(fork.is_some(), "a Y further up");
}

#[test]
fn a_side_road_leaving_at_a_sharp_angle_is_brought_square() {
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (100.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "residential")], &[(100.0, 0.0), (200.0, 0.0)], &[2, 3]),
        way(3, &[("highway", "service")], &[(100.0, 0.0), (140.0, 12.0), (180.0, 40.0)], &[2, 4, 5]),
    ];
    let net = network(&ways);
    let side = net.streets.iter().find(|s| s.class == 2).unwrap();
    let (a, b) = (side.axis[0], side.axis[1]);
    let ang = (b - a).normalize().dot(DVec2::X).abs();
    assert!(ang < 0.5, "meets the street at {:.0} deg: {:?}", ang.acos().to_degrees(), side.axis);
    assert!((a - DVec2::new(100.0, 0.0)).length() > 3.0);
}

#[test]
fn a_drive_ending_short_of_a_street_is_joined_to_it_as_a_t() {
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "service")], &[(100.0, 60.0), (100.0, 5.0)], &[3, 4]),
    ];
    let net = network(&ways);
    let t = net.nodes.iter().position(|p| (*p - DVec2::new(100.0, 0.0)).length() < 0.5).expect("a node on the street under the drive");
    assert_eq!(net.degree(t), 3, "{:?}", net.streets.iter().map(|s| s.ends).collect::<Vec<_>>());
    // a parallel drive beside it is left alone
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "service")], &[(20.0, 8.0), (120.0, 8.0)], &[3, 4]),
    ];
    let net = network(&ways);
    assert!(net.nodes.iter().all(|n| net.degree(net.nodes.iter().position(|q| q == n).unwrap()) <= 2));
}

#[test]
fn settled_paths_bend_through_two_way_nodes_and_stop_at_the_corridor() {
    // a yard path drawn as two ways meeting at a corner, its far end running into a street
    let ways = vec![
        way(1, &[("highway", "residential")], &[(0.0, 0.0), (200.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "footway")], &[(60.0, 80.0), (60.0, 40.0)], &[3, 4]),
        way(3, &[("highway", "footway")], &[(60.0, 40.0), (100.0, 40.0), (100.0, 3.0)], &[4, 5, 6]),
    ];
    let mut net = network(&ways);
    net.settle_paths();
    assert_eq!(net.path_edges.len(), 1, "one path through the two-way node: {:?}", net.path_edges);
    let c = net.corridor(0);
    let kerb = net.streets[0].width * 0.5;
    let (pts, _) = &net.path_edges[0];
    // onto the sidewalk by 1.5 m at the most, never onto the carriageway
    for p in pts {
        assert!(p.y.abs() >= c - 1.6 && p.y.abs() > kerb + 0.5, "too far in ({c}, kerb {kerb}): {p:?}");
    }
    // it reaches the sidewalk, not stopping short
    let lowest = pts.iter().map(|p| p.y).fold(f64::MAX, f64::min);
    assert!(lowest < c - 1.0, "{lowest} vs {c}");
    // fitted, it runs smoothly through the corner
    let segs = fit_g1(pts, 3);
    assert!(max_break(&segs) < 0.02 && max_gap(&segs) < 0.01, "{segs:?}");
}

#[test]
fn a_motorway_drawn_as_two_carriageways_is_one_road() {
    // (motorways are one-way without a tag; side streets need not line up)
    let ways = vec![
        way(1, &[("highway", "motorway")], &[(0.0, 0.0), (500.0, 0.0)], &[1, 2]),
        way(2, &[("highway", "motorway")], &[(500.0, 30.0), (0.0, 30.0)], &[3, 4]),
    ];
    let net = network(&ways);
    assert_eq!(net.streets.len(), 1, "{:?}", net.streets.iter().map(|s| (s.median, s.oneway)).collect::<Vec<_>>());
    assert!(net.streets[0].median > 25.0);
}

#[test]
fn a_one_way_pair_with_cross_streets_on_each_side_at_other_places_pairs_piece_by_piece() {
    let ways = vec![
        way(1, &[("highway", "primary"), ("oneway", "yes")], &[(0.0, 0.0), (150.0, 0.0), (400.0, 0.0)], &[1, 2, 3]),
        way(2, &[("highway", "primary"), ("oneway", "yes")], &[(400.0, 14.0), (250.0, 14.0), (0.0, 14.0)], &[4, 5, 6]),
        way(3, &[("highway", "residential")], &[(150.0, -80.0), (150.0, 0.0)], &[7, 2]),
        way(4, &[("highway", "residential")], &[(250.0, 14.0), (250.0, 90.0)], &[5, 8]),
    ];
    let net = network(&ways);
    let div = net.streets.iter().filter(|s| s.median > 0.0).count();
    let one_way = net.streets.iter().filter(|s| s.oneway).count();
    assert_eq!((div, one_way), (3, 0), "{:?}", net.streets.iter().map(|s| (s.class, s.median, s.oneway, s.ends)).collect::<Vec<_>>());
}

#[test]
fn a_street_split_short_before_a_junction_is_one_divided_arm() {
    // (a street forks 40 m before a divided road into two one-way halves round a traffic
    // island, each meeting its own carriageway, as OSM draws it: the junction has four arms,
    // one divided street each way, not six)
    let ow = [("highway", "tertiary"), ("oneway", "yes"), ("name", "M")];
    let main = [("highway", "secondary"), ("oneway", "yes"), ("name", "B")];
    let ways = vec![
        way(1, &[("highway", "tertiary"), ("name", "M")], &[(0.0, 150.0), (0.0, 50.0)], &[1, 2]),
        way(2, &ow, &[(0.0, 50.0), (-4.0, 30.0), (-5.0, 12.0)], &[2, 3, 4]),
        way(3, &ow, &[(5.0, 12.0), (4.0, 30.0), (0.0, 50.0)], &[5, 6, 2]),
        // (the divided road: its carriageways 24 m apart, the split street's halves meeting the
        // northern one; its own carriageways cross over the median as short pieces)
        way(4, &main, &[(-200.0, 12.0), (-5.0, 12.0), (5.0, 12.0), (200.0, 12.0)], &[10, 4, 5, 11]),
        way(5, &main, &[(200.0, -12.0), (5.0, -12.0), (-5.0, -12.0), (-200.0, -12.0)], &[12, 13, 14, 15]),
        way(6, &[("highway", "tertiary"), ("oneway", "yes"), ("name", "M")], &[(-5.0, 12.0), (-5.0, -12.0)], &[4, 14]),
        way(7, &[("highway", "tertiary"), ("oneway", "yes"), ("name", "M")], &[(5.0, -12.0), (5.0, 12.0)], &[13, 5]),
    ];
    let net = network(&ways);
    let split: Vec<&Street> = net.streets.iter().filter(|s| s.name == "M" && s.median > 0.0).collect();
    assert!(!split.is_empty(), "{:?}", net.streets.iter().map(|s| (&s.name, s.oneway, s.median, s.ends)).collect::<Vec<_>>());
    assert!(net.streets.iter().filter(|s| s.name == "M").all(|s| !s.oneway), "no one-way half left: {:?}", net.streets.iter().map(|s| (&s.name, s.oneway, s.median)).collect::<Vec<_>>());
}

#[test]
fn a_grass_verge_separates_a_footway_from_the_kerb() {
    let ways = vec![
        way(1, &[("highway", "residential"), ("oneway", "yes")], &[(0., 0.), (120., 0.)], &[1, 2]),
        way(2, &[("highway", "footway")], &[(0., 8.), (120., 8.)], &[3, 4]),
    ];
    let net = network(&ways);
    assert!(net.sidewalks.is_empty());
    assert_eq!(net.paths.len(), 1);
    assert!(net.streets[0].walk(0) <= 1.8);
}

#[test]
fn yard_turns_keep_the_inside_kerb_moving_forward() {
    let axis = [(0.,0.), (12.87,45.58), (34.28,40.44), (36.83,41.21),
        (45.67,70.83), (44.35,77.13), (35.29,80.92), (10.78,88.46), (-12.43,94.71)]
        .map(|(x,y)| DVec2::new(x,y));
    let pieces = fit_road(&axis, 2, 3.7);
    assert!(pieces.iter().all(|g| g.radius == 0. || g.radius.abs() > 3.7));
    assert!(pieces[0].start.distance(axis[0]) < 0.01);
    assert!(pieces.last().unwrap().end().distance(axis[8]) < 0.01);
    assert!(max_gap(&pieces) < 0.01 && max_break(&pieces) < 0.02);
    assert!(pieces.iter().any(|g| g.end().distance(axis[2]) < 10.));
}
