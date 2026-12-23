//! Stage B on the real OSM extracts (skipped without them): streets join their nodes, never
//! overlap but at them, footways never split them, divided roads and rings are found.
//! `ROADNET_STREETS_SVG=<dir>` also draws each extract's street net there for looking at.

use std::collections::BTreeMap;
use std::fmt::Write;

use openmapper_roadnet::geom::{self, Bbox, V2};
use openmapper_roadnet::streets::{self, StreetNet};
use openmapper_roadnet::topo::{self, Kind};

fn nets() -> Vec<(String, openmapper_roadnet::Input, StreetNet)> {
    openmapper_roadnet::fixture::names()
        .into_iter()
        .filter_map(|n| {
            let i = openmapper_roadnet::fixture::load(&n, 450.0)?;
            let g = topo::build(&i);
            let net = streets::build(&g, &i);
            Some((n, i, net))
        })
        .collect()
}

fn agree(net: &StreetNet, x: usize, y: usize) -> bool {
    let (a, b) = (&net.streets[x], &net.streets[y]);
    (a.kind, a.link, a.oneway, a.divided.is_some(), a.layer, a.bridge, a.tunnel) == (b.kind, b.link, b.oneway, b.divided.is_some(), b.layer, b.bridge, b.tunnel)
}

/// Places where two streets (on one level, at grade) cross or run on each other away from the
/// nodes they share.
fn overlaps(net: &StreetNet) -> Vec<(usize, usize, V2)> {
    let mut grid = geom::Grid::new(20.0);
    let mut segs: Vec<(usize, V2, V2)> = Vec::new();
    for (i, s) in net.streets.iter().enumerate() {
        if s.ring.is_some() || s.bridge || s.tunnel {
            continue;
        }
        for w in s.axis.windows(2) {
            grid.insert(segs.len(), Bbox::of(w));
            segs.push((i, w[0], w[1]));
        }
    }
    // (at a node they share: within 3 m, or farther where they leave it at a shallow angle, a
    // slip road parting from its road, as OSM draws it)
    let near_shared = |i: usize, j: usize, x: V2| {
        let (a, b) = (&net.streets[i], &net.streets[j]);
        let leave = |s: &streets::Street, n: usize| geom::end_heading(&s.axis, s.to == n, 15.0);
        [a.from, a.to].iter().any(|&n| {
            if n != b.from && n != b.to {
                return false;
            }
            let d = (net.nodes[n].at - x).length();
            d < 3.0 || (d < 30.0 && geom::turn(leave(a, n), leave(b, n)).abs() < 25.0)
        })
    };
    let mut out = Vec::new();
    for (k, &(i, a, b)) in segs.iter().enumerate() {
        for m in grid.query(Bbox::of(&[a, b])) {
            let (j, c, d) = segs[m];
            if m <= k || i == j || net.streets[i].layer != net.streets[j].layer {
                continue;
            }
            if let Some((t, _)) = geom::seg_cross(a, b, c, d) {
                let x = a.lerp(b, t);
                if !near_shared(i, j, x) {
                    out.push((i, j, x));
                }
            }
        }
    }
    // running on each other: a stretch of one within 0.5 m of another
    for (i, s) in net.streets.iter().enumerate() {
        if s.ring.is_some() || s.bridge || s.tunnel {
            continue;
        }
        let len = geom::length(&s.axis);
        let mut x = 3.0;
        while x < len - 3.0 {
            let p = geom::point_at(&s.axis, x).0;
            for m in grid.query(Bbox::of(&[p]).grow(0.5)) {
                let (j, c, d) = segs[m];
                if j != i && net.streets[j].layer == s.layer && geom::dist_to_segment(p, c, d) < 0.5 && !near_shared(i, j, p) && !out.iter().any(|o| (o.2 - p).length() < 3.0) {
                    out.push((i, j, p));
                }
            }
            x += 2.0;
        }
    }
    out
}

#[test]
fn streets_are_clean_on_every_extract() {
    let mut failures = Vec::new();
    for (name, input, net) in nets() {
        let inc = net.incidence();
        let divided = net.streets.iter().filter(|s| s.divided.is_some()).count();
        let oneway = net.streets.iter().filter(|s| s.oneway && s.ring.is_none()).count();
        let crossings = net.paths.iter().filter(|p| p.crossing).count();
        let sidewalks = net.streets.iter().flat_map(|s| s.sidewalk).filter(|s| matches!(s, streets::Sidewalk::Yes(Some(_)))).count();
        eprintln!(
            "{name}: {} nodes, {} streets ({divided} divided, {oneway} one-way), {} rings {:?}, {} merges, {} paths ({crossings} crossings), {sidewalks} sidewalk sides measured",
            net.nodes.len(),
            net.streets.len(),
            net.rings.len(),
            net.rings.iter().map(|r| (r.radius * 10.0).round() / 10.0).collect::<Vec<_>>(),
            net.merges.len(),
            net.paths.len()
        );
        for n in &net.notes {
            eprintln!("  {n}");
        }
        let clip = input.clip.grow(1e-6);
        for (i, s) in net.streets.iter().enumerate() {
            assert!(s.axis.len() >= 2, "{name}: street {i} has no axis");
            if s.ring.is_none() {
                assert!((s.axis[0] - net.nodes[s.from].at).length() < 1e-6, "{name}: street {i} starts off its node");
                assert!((s.axis[s.axis.len() - 1] - net.nodes[s.to].at).length() < 1e-6, "{name}: street {i} ends off its node");
                assert!(s.from != s.to, "{name}: street {i} is a loop");
            }
            assert!(s.axis.iter().all(|p| clip.contains(*p)), "{name}: street {i} leaves the clip");
            assert!(s.kind.is_road());
            if let Some(d) = s.divided {
                assert!((1.0..=60.0).contains(&d), "{name}: street {i} divided by {d}");
            }
        }
        // no node of two agreeing streets (a footway or a dropped stub never splits a road)
        for (n, v) in inc.iter().enumerate() {
            if v.len() == 2 && v[0].0 != v[1].0 && !net.nodes[n].map_edge && !net.rings.iter().any(|r| r.node == n) && agree(&net, v[0].0, v[1].0) {
                let (x, y) = (&net.streets[v[0].0], &net.streets[v[1].0]);
                let flow = !x.oneway || (v[0].1 != v[1].1);
                let loop_halves = (x.from == y.to && x.to == y.from) || (x.from == y.from && x.to == y.to);
                if flow && !loop_halves {
                    failures.push(format!("{name}: node {n} at {:?} joins two agreeing streets {} and {}", net.nodes[n].at, v[0].0, v[1].0));
                }
            }
        }
        for r in &net.rings {
            assert!((r.radius >= 6.0) && r.radius <= 70.0);
            assert!((net.nodes[r.node].at - r.centre).length() < 1e-6, "{name}: ring node off its centre");
            assert!(inc[r.node].len() >= 2, "{name}: a ring with fewer than two roads onto it at {:?}", r.centre);
        }
        for m in &net.merges {
            assert!(m.ramp != m.main_in && m.ramp != m.main_out && m.main_in != m.main_out);
        }
        let ov = overlaps(&net);
        for (i, j, x) in &ov {
            failures.push(format!("{name}: streets {i} ({:?} {:?}) and {j} ({:?} {:?}) overlap at {x:?}", net.streets[*i].kind, net.streets[*i].ways, net.streets[*j].kind, net.streets[*j].ways));
        }
        if let Some(dir) = std::env::var_os("ROADNET_STREETS_SVG") {
            let p = std::path::Path::new(&dir).join(format!("{name}.svg"));
            std::fs::write(&p, draw(&net, input.clip, &ov)).unwrap();
        }
    }
    for f in &failures {
        eprintln!("{f}");
    }
    assert!(failures.is_empty(), "{} failures", failures.len());
}

#[test]
fn divided_roads_and_rings_where_osm_has_them() {
    for (name, _, net) in nets() {
        let divided = net.streets.iter().filter(|s| s.divided.is_some()).count();
        let rings = net.rings.len();
        if ["moscow", "mkad", "spandau", "milton", "evry"].contains(&name.as_str()) {
            assert!(divided >= if name == "moscow" { 1 } else { 5 }, "{name}: {divided} divided streets");
        }
        if ["evry", "milton"].contains(&name.as_str()) {
            assert!(rings >= 2, "{name}: {rings} rings");
        }
        for r in &net.rings {
            assert!(r.radius >= 6.0 && r.radius <= 70.0);
        }
        // one-way streets left that look like a divided road's two halves
        let ones: Vec<usize> = (0..net.streets.len()).filter(|&i| net.streets[i].oneway && !net.streets[i].link && net.streets[i].ring.is_none() && net.streets[i].kind.class() <= 1).collect();
        let mut left = Vec::new();
        for &i in &ones {
            for &j in &ones {
                if j <= i {
                    continue;
                }
                let (a, b) = (&net.streets[i], &net.streets[j]);
                if a.kind != b.kind || a.layer != b.layer {
                    continue;
                }
                let (la, lb) = (geom::length(&a.axis), geom::length(&b.axis));
                let short = if la <= lb { a } else { b };
                let long = if la <= lb { b } else { a };
                let ls = la.min(lb);
                if ls < 40.0 {
                    continue;
                }
                let mut n = 0;
                let k = (ls / 3.0) as usize;
                for s in 0..k {
                    let (p, t) = geom::point_at(&short.axis, (s as f64 + 0.5) * 3.0);
                    let (al, off) = geom::project(&long.axis, p);
                    let (_, tl) = geom::point_at(&long.axis, al);
                    let q = geom::point_at(&long.axis, al).0;
                    // (not with another road running between them)
                    let between = net.streets.iter().enumerate().any(|(k, o)| {
                        k != i && k != j && o.ring.is_none() && o.axis.windows(2).any(|w| (w[1] - w[0]).normalize_or(V2::Y).dot(t).abs() > 0.85 && geom::seg_cross(p, q, w[0], w[1]).is_some())
                    });
                    if (5.0..=40.0).contains(&off.abs()) && t.dot(tl) < -0.94 && !between {
                        n += 1;
                    }
                }
                if n as f64 >= 0.8 * k as f64 {
                    left.push((i, j));
                }
            }
        }
        eprintln!("{name}: {} divided streets, {} rings; one-way pairs left unpaired: {:?}", divided, rings, left.iter().map(|(i, j)| (net.streets[*i].ways.clone(), net.streets[*j].ways.clone())).collect::<Vec<_>>());
        assert!(left.len() <= 2, "{name}: {} one-way pairs left unpaired", left.len());
    }
}

#[test]
fn footways_never_split_roads() {
    for (name, input, net) in nets() {
        let g = topo::build(&input);
        // a road node with two road edges that agree, any number of paths: never a street node
        let ginc = g.incidence();
        let node_of: BTreeMap<usize, usize> = net.nodes.iter().enumerate().flat_map(|(i, n)| n.graph.iter().map(move |&x| (x, i))).collect();
        let inc = net.incidence();
        for (n, v) in ginc.iter().enumerate() {
            let roads: Vec<usize> = v.iter().copied().filter(|&e| g.edges[e].kind.is_road()).collect();
            if roads.len() != 2 || roads.len() == v.len() {
                continue;
            }
            let (x, y) = (&g.edges[roads[0]], &g.edges[roads[1]]);
            let same = (x.kind, x.link, x.oneway, x.roundabout, x.layer, x.bridge, x.tunnel) == (y.kind, y.link, y.oneway, y.roundabout, y.layer, y.bridge, y.tunnel);
            if !same || g.nodes[n].map_edge {
                continue;
            }
            if let Some(&s) = node_of.get(&n) {
                assert!(inc[s].len() != 2 || !agree(&net, inc[s][0].0, inc[s][1].0), "{name}: a footway splits a road at {:?}", g.nodes[n].at);
            }
        }
        // the paths are only paths
        assert!(net.paths.iter().all(|p| !p.kind.is_road() || p.kind == Kind::Busway));
    }
}

#[test]
fn deterministic() {
    if let Some(i) = openmapper_roadnet::fixture::load("evry", 450.0) {
        let a = serde_json::to_string(&streets::build(&topo::build(&i), &i)).unwrap();
        let b = serde_json::to_string(&streets::build(&topo::build(&i), &i)).unwrap();
        assert_eq!(a, b);
    }
}

/// The net as an SVG: streets coloured by kind (divided ones thick, one-way ones dashed),
/// rings as circles, paths thin (crossings red), nodes as dots, overlaps as red rings.
fn draw(net: &StreetNet, clip: Bbox, bad: &[(usize, usize, V2)]) -> String {
    let k = 2.0;
    let (w, h) = ((clip.max.x - clip.min.x) * k, (clip.max.y - clip.min.y) * k);
    let tr = |p: V2| ((p.x - clip.min.x) * k, (clip.max.y - p.y) * k);
    let line = |pts: &[V2]| pts.iter().map(|p| tr(*p)).map(|(x, y)| format!("{x:.1},{y:.1}")).collect::<Vec<_>>().join(" ");
    let mut s = String::new();
    let _ = writeln!(s, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\"><rect width=\"100%\" height=\"100%\" fill=\"white\"/>");
    for p in &net.paths {
        let c = if p.crossing { "#e33" } else { "#9a9" };
        let _ = writeln!(s, "<polyline points=\"{}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"1.2\"/>", line(&p.pts));
    }
    for r in &net.rings {
        let (x, y) = tr(r.centre);
        let _ = writeln!(s, "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"{:.1}\" fill=\"none\" stroke=\"#c0c\" stroke-width=\"{:.1}\" opacity=\"0.5\"/>", r.radius * k, r.lanes as f64 * 4.0 * k);
    }
    for st in &net.streets {
        let c = match st.kind {
            Kind::Motorway => "#d22",
            Kind::Trunk => "#e60",
            Kind::Primary => "#e90",
            Kind::Secondary => "#cb0",
            Kind::Tertiary => "#7a0",
            Kind::Residential | Kind::Unclassified => "#36c",
            Kind::LivingStreet => "#69c",
            Kind::Service => "#888",
            Kind::Track => "#a74",
            Kind::Busway => "#0aa",
            _ => "#000",
        };
        let width = if st.ring.is_some() { 1.0 } else if let Some(d) = st.divided { d * k * 0.5 } else { 3.0 };
        let dash = if st.oneway { " stroke-dasharray=\"8,4\"" } else { "" };
        let op = if st.bridge { 0.5 } else { 0.85 };
        let _ = writeln!(s, "<polyline points=\"{}\" fill=\"none\" stroke=\"{c}\" stroke-width=\"{width:.1}\" opacity=\"{op}\"{dash}/>", line(&st.axis));
        if st.divided.is_some() {
            let _ = writeln!(s, "<polyline points=\"{}\" fill=\"none\" stroke=\"white\" stroke-width=\"1\"/>", line(&st.axis));
        }
        for (i, sw) in st.sidewalk.iter().enumerate() {
            if let streets::Sidewalk::Yes(Some(wd)) = sw {
                let off = (if i == 0 { -1.0 } else { 1.0 }) * (st.divided.unwrap_or(0.0) * 0.5 + 5.0 + wd * 0.5);
                let _ = writeln!(s, "<polyline points=\"{}\" fill=\"none\" stroke=\"#bbb\" stroke-width=\"{:.1}\" opacity=\"0.6\"/>", line(&geom::offset(&st.axis, off)), wd * k);
            }
        }
    }
    let inc = net.incidence();
    for (i, n) in net.nodes.iter().enumerate() {
        let (x, y) = tr(n.at);
        let c = match inc[i].len() {
            0 => "#c0c",
            1 => "#999",
            2 => "#0c0",
            _ => "#000",
        };
        let _ = writeln!(s, "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"2.5\" fill=\"{c}\"/>");
    }
    for m in &net.merges {
        let (x, y) = tr(net.nodes[m.node].at);
        let _ = writeln!(s, "<rect x=\"{:.1}\" y=\"{:.1}\" width=\"10\" height=\"10\" fill=\"none\" stroke=\"#0a0\" stroke-width=\"2\"/>", x - 5.0, y - 5.0);
    }
    for (_, _, p) in bad {
        let (x, y) = tr(*p);
        let _ = writeln!(s, "<circle cx=\"{x:.1}\" cy=\"{y:.1}\" r=\"12\" fill=\"none\" stroke=\"red\" stroke-width=\"3\"/>");
    }
    s.push_str("</svg>\n");
    s
}

/// `ROADNET_DBG=name,x,y`: the streets and graph edges near a place, for looking into one.
#[test]
#[ignore]
fn dump_near() {
    let Ok(v) = std::env::var("ROADNET_DBG") else { return };
    let p: Vec<&str> = v.split(',').collect();
    let (name, at) = (p[0], V2::new(p[1].parse().unwrap(), p[2].parse().unwrap()));
    let r: f64 = p.get(3).and_then(|x| x.parse().ok()).unwrap_or(40.0);
    let i = openmapper_roadnet::fixture::load(name, 450.0).unwrap();
    let g = topo::build(&i);
    for (k, e) in g.edges.iter().enumerate() {
        if geom::dist_to_line(&e.pts, at) < r && e.kind.is_road() {
            eprintln!("edge {k}: {}→{} way {} {:?} link {} oneway {} ra {} layer {} br {} len {:.1} pts {:?}", e.a, e.b, e.way, e.kind, e.link, e.oneway, e.roundabout, e.layer, e.bridge, geom::length(&e.pts), e.pts.iter().map(|p| (p.x.round(), p.y.round())).collect::<Vec<_>>());
        }
    }
    let net = streets::build(&g, &i);
    for (k, s) in net.streets.iter().enumerate() {
        if geom::dist_to_line(&s.axis, at) < r {
            eprintln!("street {k}: {}→{} {:?} link {} oneway {} div {:?} ring {:?} ways {:?} len {:.1} axis {:?}", s.from, s.to, s.kind, s.link, s.oneway, s.divided, s.ring, s.ways, geom::length(&s.axis), s.axis.iter().map(|p| (p.x.round(), p.y.round())).collect::<Vec<_>>());
        }
    }
    for (k, n) in net.nodes.iter().enumerate() {
        if (n.at - at).length() < r {
            eprintln!("node {k}: {:?} graph {:?} edge {}", (n.at.x.round(), n.at.y.round()), n.graph, n.map_edge);
        }
    }
}

/// Roundabout pieces left as ordinary streets (not round, too big, cut by the map's edge).
#[test]
#[ignore]
fn dump_rings() {
    for (name, input, net) in nets() {
        let g = topo::build(&input);
        let ra: Vec<&topo::Edge> = g.edges.iter().filter(|e| e.roundabout).collect();
        let in_rings: usize = net.streets.iter().filter(|s| s.ring.is_some()).count();
        let mut ways: Vec<i64> = ra.iter().map(|e| e.way).collect();
        ways.sort();
        ways.dedup();
        let left: Vec<i64> = ways.iter().copied().filter(|w| !net.rings.iter().any(|r| r.ways.contains(w))).collect();
        eprintln!("{name}: {} roundabout edges, {in_rings} ring streets, rings {:?}, ways left {:?}", ra.len(), net.rings.iter().map(|r| (r.centre.x.round(), r.centre.y.round(), r.radius.round())).collect::<Vec<_>>(), left);
    }
}

/// Parts of the extracts (every third way left out, small clips round odd places): no panics,
/// the same guarantees.
#[test]
fn survives_damaged_and_small_inputs() {
    for name in openmapper_roadnet::fixture::names() {
        for (half, skip) in [(450.0, 3i64), (450.0, 5), (120.0, 0), (60.0, 0)] {
            let Some(mut i) = openmapper_roadnet::fixture::load(&name, half) else { continue };
            if skip > 0 {
                i.ways.retain(|w| w.id % skip != 1);
            }
            for shift in [V2::ZERO, V2::new(170.0, -230.0), V2::new(-260.0, 140.0)] {
                if half > 200.0 && shift != V2::ZERO {
                    continue;
                }
                let mut j = i.clone();
                j.clip = Bbox { min: j.clip.min + shift, max: j.clip.max + shift };
                let g = topo::build(&j);
                let net = streets::build(&g, &j);
                let clip = j.clip.grow(1e-6);
                for s in &net.streets {
                    assert!(s.axis.len() >= 2 && s.axis.iter().all(|p| clip.contains(*p) && p.x.is_finite()), "{name} {half} {skip}");
                    if s.ring.is_none() {
                        assert!((s.axis[0] - net.nodes[s.from].at).length() < 1e-6 && s.from != s.to);
                    }
                }
            }
        }
    }
}

/// Pairs of streets on one level whose axes run closer than 3 m to each other over more than
/// 10 m: (street, street, metres close).
fn close_pairs(net: &StreetNet) -> Vec<(usize, usize, f64)> {
    let mut grid = geom::Grid::new(20.0);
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
    let level = |s: &streets::Street| (s.layer, s.bridge, s.tunnel);
    let mut close: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (i, s) in net.streets.iter().enumerate() {
        if s.ring.is_some() {
            continue;
        }
        let len = geom::length(&s.axis);
        let n = (len / 1.0).ceil().max(1.0) as usize;
        let step = len / n as f64;
        for k in 0..n {
            let p = geom::point_at(&s.axis, (k as f64 + 0.5) * step).0;
            // (inside a ring's junction the roads onto it run in to its centre together)
            if net.rings.iter().any(|r| (p - r.centre).length() < r.radius + 8.0) {
                continue;
            }
            let mut hit: Vec<usize> = Vec::new();
            for m in grid.query(Bbox::of(&[p]).grow(3.0)) {
                let (j, a, b) = segs[m];
                if j != i && level(&net.streets[j]) == level(s) && geom::dist_to_segment(p, a, b) < 3.0 && !hit.contains(&j) {
                    hit.push(j);
                }
            }
            for j in hit {
                *close.entry((i.min(j), i.max(j))).or_default() += step * 0.5;
            }
        }
    }
    close.into_iter().filter(|(_, l)| *l > 10.0).map(|((i, j), l)| (i, j, l)).collect()
}

#[test]
fn no_two_streets_run_on_each_other() {
    let mut bad = Vec::new();
    for (name, _, net) in nets() {
        for (i, j, l) in close_pairs(&net) {
            let d = |k: usize| {
                let s = &net.streets[k];
                format!("{k} {:?}{} ow={} div={:?} {}→{} ways {:?} len {:.0}", s.kind, if s.link { " link" } else { "" }, s.oneway, s.divided.map(|d| d.round()), s.from, s.to, s.ways, geom::length(&s.axis))
            };
            bad.push(format!("{name}: {l:.0} m close: [{}] [{}]", d(i), d(j)));
        }
    }
    for b in &bad {
        eprintln!("{b}");
    }
    assert!(bad.is_empty(), "{} pairs of streets run on each other", bad.len());
}
