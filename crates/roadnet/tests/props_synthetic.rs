//! Stage G on a hand-made design: an avenue with a grass median and verges, a street with an
//! S-bend and no verges, a street with verges where OSM has its own lamps, a junction, a path
//! running onto the avenue's sidewalk, a zebra, and OSM's furniture.
//!
//! `ROADNET_PROPS_SVG=<dir>` writes `props.svg` there for looking at.

use openmapper_roadnet::design::{DPath, DStreet, Design, Zebra};
use openmapper_roadnet::geom::{self, Bbox, Seg, V2};
use openmapper_roadnet::input::{Input, Point, Tags, Way};
use openmapper_roadnet::junction::{Arm, Control, EndAt, Junction, JunctionKind, Layout};
use openmapper_roadnet::props::{self, Keepout, Prop, PropKind};
use openmapper_roadnet::section::{Markings, Median, Section, Side, Surface};
use openmapper_roadnet::streets::{Sidewalk, Street, StreetNet};
use openmapper_roadnet::topo::Kind;

// ---------------------------------------------------------------------------------------
// Builders.

fn side(verge: f64, sidewalk: f64) -> Side {
    Side { shoulder: 0.0, kerb: 0.15, verge, verge_surface: Surface::Grass, sidewalk, sidewalk_surface: Surface::PavingStones }
}

fn section(lanes: (u8, u8), lane_width: f64, median: Median, median_width: f64, sides: [Side; 2]) -> Section {
    Section { lanes_fwd: lanes.0, lanes_back: lanes.1, lane_width, median, median_width, sides, surface: Surface::Asphalt, markings: Markings::default(), style: "test".into() }
}

fn street(kind: Kind, name: &str, axis: Vec<V2>, divided: Option<f64>) -> Street {
    Street {
        from: 0,
        to: 0,
        axis,
        kind,
        link: false,
        oneway: false,
        divided,
        lanes: None,
        width: None,
        sidewalk: [Sidewalk::Unknown; 2],
        ring: None,
        layer: 0,
        bridge: false,
        tunnel: false,
        lit: None,
        surface: String::new(),
        maxspeed: None,
        name: name.into(),
        ways: vec![1],
        tags: Tags::new(),
    }
}

fn point(id: i64, at: V2, k: &str, v: &str) -> Point {
    let mut tags = Tags::new();
    tags.insert(k.into(), v.into());
    Point { id, at, tags }
}

fn arm(street: usize, heading: f64, reach: f64, section: &Section) -> Arm {
    Arm { street, at_end: false, heading, shift: 0.0, reach, corner: 8.0, crosswalk: false, stop_line: false, major: false, section: section.clone(), kit: Default::default(), kit_short: false, slip: None, node: 0, need: 0.0 }
}

/// Everything the tests look at, in one place.
struct World {
    design: Design,
    input: Input,
}

const AVENUE: usize = 0;
const BEND: usize = 1;
const LAMPED: usize = 2;

fn world() -> World {
    // the avenue: 2+2 lanes, a 3.5 m grass median, 2.5 m verges, 3 m sidewalks; east from
    // the junction's east arm
    let avenue = section((2, 2), 3.5, Median::Grass, 3.5, [side(2.5, 3.0), side(2.5, 3.0)]);
    // the bend: 1+1 lanes, sidewalks only; north from the junction, an S
    let bend = section((1, 1), 3.0, Median::None, 0.0, [side(0.0, 2.5), side(0.0, 2.5)]);
    // the lamped street: 1+1 lanes, 2 m verges and sidewalks; west from the junction
    let lamped = section((1, 1), 3.0, Median::None, 0.0, [side(2.0, 2.0), side(2.0, 2.0)]);
    let centre = V2::new(-15.0, 0.0);
    let segs_a = vec![Seg::straight(V2::new(0.0, 0.0), 90.0, 220.0)];
    let s0 = Seg::straight(V2::new(-15.0, 15.0), 0.0, 50.0);
    let s1 = Seg { start: s0.end(), heading: 0.0, length: 45.0, radius: 60.0 };
    let s2 = Seg { start: s1.end(), heading: s1.end_heading(), length: 45.0, radius: -60.0 };
    let s3 = Seg::straight(s2.end(), s2.end_heading(), 60.0);
    let segs_b = vec![s0, s1, s2, s3];
    let segs_c = vec![Seg::straight(V2::new(-30.0, 0.0), 270.0, 160.0)];
    let axis = |segs: &[Seg]| geom::chain_points(segs, 5.0);
    let net = StreetNet {
        streets: vec![
            street(Kind::Secondary, "Avenue", axis(&segs_a), Some(18.0)),
            street(Kind::Residential, "Bend", axis(&segs_b), None),
            street(Kind::Residential, "Lamped", axis(&segs_c), None),
        ],
        ..Default::default()
    };
    let outline = vec![V2::new(-30.0, -15.0), V2::new(0.0, -15.0), V2::new(0.0, 15.0), V2::new(-30.0, 15.0)];
    let junction = Junction {
        centre,
        nodes: vec![0],
        arms: vec![arm(BEND, 0.0, 15.0, &bend), arm(AVENUE, 90.0, 15.0, &avenue), arm(LAMPED, 270.0, 15.0, &lamped)],
        kind: JunctionKind::Plain,
        control: Control::Uncontrolled,
        ring: None,
        outline,
    };
    let j = |arm| EndAt::Junction { junction: 0, arm };
    let streets = vec![
        DStreet { street: AVENUE, segs: segs_a, section: avenue.clone(), ends: [j(1), EndAt::MapEdge] },
        DStreet { street: BEND, segs: segs_b, section: bend.clone(), ends: [j(0), EndAt::DeadEnd] },
        DStreet { street: LAMPED, segs: segs_c, section: lamped.clone(), ends: [j(2), EndAt::MapEdge] },
    ];
    let layout = Layout { junctions: vec![junction], ends: streets.iter().map(|s| s.ends).collect(), ..Default::default() };
    // a path from the north onto the avenue's left (north) sidewalk at x = 100
    let half_a = avenue.half_width(0);
    let paths = vec![DPath { pts: vec![V2::new(100.0, 80.0), V2::new(100.0, half_a)], kind: Kind::Footway, width: 2.0, layer: 0, bridge: false, tunnel: false, way: 9 }];
    let zebras = vec![Zebra { street: BEND, along: 80.0, at: geom::chain_at(&streets[1].segs, 80.0).at }];
    let design = Design { net, sections: vec![avenue, bend, lamped], layout, streets, paths, zebras, ..Default::default() };
    // OSM: two lamps by the lamped street (north side), a bench on the avenue's roadway, a
    // hydrant on its sidewalk, a bin far from everything, a lamp in the junction, trees
    let mut points = vec![
        point(1, V2::new(-80.0, 8.5), "highway", "street_lamp"),
        point(2, V2::new(-125.0, 6.0), "highway", "street_lamp"),
        point(3, V2::new(150.0, 9.0), "amenity", "bench"),
        point(4, V2::new(60.0, -13.0), "emergency", "fire_hydrant"),
        point(5, V2::new(200.0, 120.0), "amenity", "waste_basket"),
        point(6, V2::new(-3.0, -12.0), "highway", "street_lamp"),
        point(7, V2::new(-100.0, -2.0), "natural", "tree"),
    ];
    points[2].tags.insert("backrest".into(), "yes".into());
    let input = Input {
        ways: vec![Way { id: 77, nodes: vec![], pts: vec![V2::new(140.0, 60.0), V2::new(200.0, 60.0)], tags: [("natural".to_string(), "tree_row".to_string())].into_iter().collect() }],
        points,
        clip: Bbox { min: V2::splat(-400.0), max: V2::splat(400.0) },
        seed: 7,
        ..Default::default()
    };
    World { design, input }
}

fn dstreet<'a>(d: &'a Design, street: usize) -> &'a DStreet {
    d.streets.iter().find(|s| s.street == street).unwrap()
}

/// (along, signed offset: + right) of `p` by a street's laid axis.
fn by(d: &Design, street: usize, p: V2) -> (f64, f64) {
    geom::project(&geom::chain_points(&dstreet(d, street).segs, 0.25), p)
}

/// Is `p` on any street's carriageway (kerb to kerb, the median apart)?
fn on_roadway(d: &Design, p: V2) -> bool {
    d.streets.iter().any(|st| {
        let (s, off) = by(d, st.street, p);
        let len = geom::chain_length(&st.segs);
        let side = usize::from(off > 0.0);
        s > 0.01 && s < len - 0.01 && off.abs() < st.section.kerb_offset(side) && off.abs() > st.section.median_width * 0.5
    })
}

fn props_of(w: &World) -> Vec<Prop> {
    props::street_props(&w.design, &w.input)
}

// ---------------------------------------------------------------------------------------
// Tests.

#[test]
fn lamps_stand_off_roadways_junctions_and_paths() {
    let w = world();
    let ps = props_of(&w);
    let lamps: Vec<&Prop> = ps.iter().filter(|p| p.kind == PropKind::Lamp).collect();
    assert!(lamps.len() > 10, "{} lamps", lamps.len());
    let mut paths = Keepout::new();
    for p in &w.design.paths {
        paths.add(geom::band(&p.pts, p.width * 0.5, p.width * 0.5));
    }
    for l in &lamps {
        assert!(!on_roadway(&w.design, l.at), "lamp on a roadway at {:?}", l.at);
        assert!(!geom::inside(&w.design.layout.junctions[0].outline, l.at), "lamp in the junction at {:?}", l.at);
        assert!(!paths.blocked(l.at, 0.2), "lamp on a path at {:?}", l.at);
    }
    // none within 6 m of an arm's end, none on the zebra, none at the path's mouth
    for l in lamps.iter().filter(|l| !l.mapped) {
        let (st, s) = l.street.unwrap();
        assert!(s >= 6.0 - 1e-6, "lamp {s} m from street {st}'s arm end");
        if st == BEND {
            assert!((s - 80.0).abs() >= 5.0 - 1e-6, "lamp on the zebra at {s}");
        }
        if st == AVENUE {
            let (_, off) = by(&w.design, AVENUE, l.at);
            assert!(!(off < 0.0 && (s - 100.0).abs() < 4.0), "lamp at the path's mouth at {s}");
        }
    }
}

#[test]
fn lamps_face_their_street_square() {
    let w = world();
    let ps = props_of(&w);
    let mut n = 0;
    for l in ps.iter().filter(|p| p.kind == PropKind::Lamp && p.street.is_some()) {
        let (st, s) = l.street.unwrap();
        let f = geom::chain_at(&dstreet(&w.design, st).segs, s);
        // perpendicular to the axis
        let across = geom::turn(f.heading, l.heading).abs();
        assert!((across - 90.0).abs() < 1.0, "lamp at {:?} turned {across}° to its street", l.at);
        if l.hint != "median" {
            // towards the road
            let to_axis = geom::heading_of(f.at - l.at);
            assert!(geom::turn(to_axis, l.heading).abs() < 1.0, "lamp at {:?} faces {} not {}", l.at, l.heading, to_axis);
        }
        n += 1;
    }
    assert!(n > 10);
}

#[test]
fn lamps_keep_a_regular_rhythm_and_stagger_on_wide_streets() {
    let w = world();
    let ps = props_of(&w);
    let rows = |street: usize, right: bool| -> Vec<f64> {
        let mut v: Vec<f64> = ps
            .iter()
            .filter(|p| p.kind == PropKind::Lamp && !p.mapped && p.street.is_some_and(|(s, _)| s == street))
            .filter(|p| (by(&w.design, street, p.at).1 > 0.0) == right)
            .map(|p| p.street.unwrap().1)
            .collect();
        v.sort_by(f64::total_cmp);
        v
    };
    // the avenue (no zebra): both sides, each at one even step, the left half a step out
    let (r, l) = (rows(AVENUE, true), rows(AVENUE, false));
    assert!(r.len() >= 5 && l.len() >= 4, "{r:?} {l:?}");
    let step = r[1] - r[0];
    assert!((22.0..=36.0).contains(&step), "step {step}");
    for w2 in r.windows(2) {
        assert!((w2[1] - w2[0] - step).abs() < 0.01, "uneven: {r:?}");
    }
    for s in &l {
        // a station of the left side lies half way between two of the right's
        // (the path's mouth may nudge one by up to a quarter step)
        let k = ((s - r[0]) / step - 0.5).round();
        let off = (s - (r[0] + (k + 0.5) * step)).abs();
        assert!(off < 0.01 || (off <= step * 0.25 + 1e-6 && (s - 100.0).abs() < 12.0), "left {s} not staggered: {r:?} / {l:?}");
    }
    // the bend (6 m roadway, two-way): one side only
    let (br, bl) = (rows(BEND, true), rows(BEND, false));
    assert!(br.is_empty() != bl.is_empty(), "bend lamps on both sides: {br:?} {bl:?}");
}

#[test]
fn osm_lamps_replace_made_ones_and_are_snapped() {
    let w = world();
    let ps = props_of(&w);
    let on_c: Vec<&Prop> = ps.iter().filter(|p| p.kind == PropKind::Lamp && p.street.is_some_and(|(s, _)| s == LAMPED)).collect();
    assert_eq!(on_c.len(), 2, "{on_c:?}");
    let sec = &dstreet(&w.design, LAMPED).section;
    for l in on_c {
        assert!(l.mapped);
        let (_, off) = by(&w.design, LAMPED, l.at);
        // (in the middle of the verge, in line with its trees)
        let want = sec.kerb_offset(1) + sec.sides[1].verge * 0.5;
        assert!((off.abs() - want).abs() < 0.05, "OSM lamp at offset {off}, want {want}");
    }
    // the lamp OSM has in the junction: put at its corner, outside the paved area
    let corner = ps.iter().find(|p| p.kind == PropKind::Lamp && p.hint == "corner").expect("corner lamp");
    assert!(!geom::inside(&w.design.layout.junctions[0].outline, corner.at));
}

#[test]
fn street_trees_stand_only_in_verges_and_on_grass_medians() {
    let w = world();
    let ps = props_of(&w);
    let made: Vec<&Prop> = ps.iter().filter(|p| p.kind == PropKind::Tree && !p.mapped).collect();
    assert!(made.len() > 20, "{} trees", made.len());
    let lamps: Vec<V2> = ps.iter().filter(|p| p.kind == PropKind::Lamp).map(|p| p.at).collect();
    for t in &made {
        let (st, s) = t.street.unwrap();
        assert_ne!(st, BEND, "a tree by the street with no verge");
        let sec = &dstreet(&w.design, st).section;
        let (_, off) = by(&w.design, st, t.at);
        let sd = usize::from(off > 0.0);
        let in_verge = off.abs() > sec.kerb_offset(sd) + 0.5 && off.abs() < sec.kerb_offset(sd) + sec.sides[sd].verge - 0.5;
        let in_median = off.abs() < sec.median_width * 0.5 - 1.0;
        assert!(in_verge || in_median, "tree at offset {off} of street {st}");
        assert!(s >= 10.0 - 1e-6, "tree {s} m from a junction");
        assert!(lamps.iter().all(|l| l.distance(t.at) >= 4.0 - 1e-6), "tree on a lamp at {:?}", t.at);
        assert!((0.8..=1.2).contains(&t.scale));
        assert!(!on_roadway(&w.design, t.at));
    }
    // the OSM tree on the lamped street's roadway: moved into its verge
    let osm = ps.iter().find(|p| p.kind == PropKind::Tree && p.mapped && p.street.is_some()).expect("OSM tree snapped");
    assert!(!on_roadway(&w.design, osm.at));
}

#[test]
fn osm_furniture_is_put_off_the_roadway_facing_the_street() {
    let w = world();
    let ps = props_of(&w);
    let bench = ps.iter().find(|p| p.kind == PropKind::Bench).expect("bench");
    assert!(!on_roadway(&w.design, bench.at), "bench at {:?}", bench.at);
    let (s, off) = by(&w.design, AVENUE, bench.at);
    let f = geom::chain_at(&dstreet(&w.design, AVENUE).segs, s);
    assert!(off < 0.0 && geom::turn(geom::heading_of(f.at - bench.at), bench.heading).abs() < 1.0);
    let hydrant = ps.iter().find(|p| p.kind == PropKind::Hydrant).expect("hydrant");
    assert!(!on_roadway(&w.design, hydrant.at));
    let bin = ps.iter().find(|p| p.kind == PropKind::Bin).expect("bin");
    assert_eq!(bin.at, V2::new(200.0, 120.0));
    assert!(bin.street.is_none());
}

#[test]
fn everything_is_the_same_each_time() {
    let w = world();
    let (a, b) = (props_of(&w), props_of(&w));
    assert_eq!(a.len(), b.len());
    for (p, q) in a.iter().zip(&b) {
        assert_eq!((p.kind, p.at, p.heading, p.street, p.mapped), (q.kind, q.at, q.heading, q.street, q.mapped));
    }
}

#[test]
fn keepout_covers_streets_junctions_and_paths() {
    let w = world();
    let k = Keepout::of_design(&w.design);
    assert!(k.blocked(V2::new(50.0, 14.0), 0.0)); // the avenue's sidewalk
    assert!(k.blocked(V2::new(-15.0, 0.0), 0.0)); // the junction
    assert!(k.blocked(V2::new(100.5, 50.0), 0.0)); // the path
    assert!(!k.blocked(V2::new(50.0, 30.0), 0.0));
}

#[test]
fn sowing_is_poisson_dense_as_asked_and_kept_out() {
    let sq = |x0: f64, y0: f64, s: f64| vec![V2::new(x0, y0), V2::new(x0 + s, y0), V2::new(x0 + s, y0 + s), V2::new(x0, y0 + s)];
    // 1 ha, nothing kept out
    let pts = props::sow(&sq(0.0, 0.0, 100.0), 300.0, 3.0, 0.0, &Keepout::new(), 5);
    assert!((pts.len() as f64 - 300.0).abs() < 30.0, "{} trees in 1 ha at 300/ha", pts.len());
    let mut min = f64::INFINITY;
    for i in 0..pts.len() {
        for j in i + 1..pts.len() {
            min = min.min(pts[i].distance(pts[j]));
        }
    }
    assert!(min >= 3.0 - 1e-9, "trees {min} m apart");
    // sparse: still spread evenly (no two closer than well over the spacing)
    let sparse = props::sow(&sq(0.0, 0.0, 100.0), 40.0, 3.0, 0.0, &Keepout::new(), 5);
    assert!((sparse.len() as f64 - 40.0).abs() < 6.0, "{} at 40/ha", sparse.len());
    // a road through it and a pond: nothing there
    let mut keep = Keepout::new();
    keep.add(geom::band(&[V2::new(-10.0, 50.0), V2::new(110.0, 50.0)], 5.0, 5.0));
    keep.add(sq(10.0, 10.0, 20.0));
    let kept = props::sow(&sq(0.0, 0.0, 100.0), 300.0, 3.0, 1.0, &keep, 5);
    assert!(kept.iter().all(|p| !keep.blocked(*p, 1.0)));
    assert!(kept.iter().all(|p| geom::inside(&sq(0.0, 0.0, 100.0), *p)));
    assert!(kept.len() > 150 && kept.len() < pts.len());
    // the same each time, another seed another pattern
    assert_eq!(kept, props::sow(&sq(0.0, 0.0, 100.0), 300.0, 3.0, 1.0, &keep, 5));
    assert_ne!(pts, props::sow(&sq(0.0, 0.0, 100.0), 300.0, 3.0, 0.0, &Keepout::new(), 6));
    // a 10 ha wood quickly
    let t = std::time::Instant::now();
    let wood = props::sow(&sq(0.0, 0.0, 316.0), 400.0, 3.0, 0.0, &Keepout::new(), 1);
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    eprintln!("10 ha wood: {} trees in {ms:.1} ms", wood.len());
    assert!(ms < 50.0, "{ms} ms");
    // bad input: nothing, no panic
    assert!(props::sow(&[], 100.0, 3.0, 0.0, &Keepout::new(), 1).is_empty());
    assert!(props::sow(&sq(0.0, 0.0, 10.0), f64::NAN, 3.0, 0.0, &Keepout::new(), 1).is_empty());
}

#[test]
fn draw_for_looking() {
    let Some(dir) = std::env::var_os("ROADNET_PROPS_SVG") else { return };
    let w = world();
    let ps = props_of(&w);
    let view = Bbox { min: V2::new(-200.0, -60.0), max: V2::new(240.0, 220.0) };
    let k = 4.0;
    let tx = |p: V2| ((p.x - view.min.x) * k, (view.max.y - p.y) * k);
    let poly = |ring: &[V2], fill: &str| {
        let s: Vec<String> = ring.iter().map(|p| { let (x, y) = tx(*p); format!("{x:.1},{y:.1}") }).collect();
        format!("<polygon points=\"{}\" fill=\"{fill}\" stroke=\"none\"/>\n", s.join(" "))
    };
    let (wpx, hpx) = ((view.max.x - view.min.x) * k, (view.max.y - view.min.y) * k);
    let mut svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{wpx}\" height=\"{hpx}\"><rect width=\"100%\" height=\"100%\" fill=\"#dfe8d0\"/>\n");
    for st in &w.design.streets {
        let pts = geom::chain_points(&st.segs, 1.0);
        let sec = &st.section;
        svg += &poly(&geom::band(&pts, sec.half_width(0), sec.half_width(1)), "#c9c4bb");
        svg += &poly(&geom::band(&pts, sec.kerb_offset(0) + sec.sides[0].verge, sec.kerb_offset(1) + sec.sides[1].verge), "#8fbf6a");
        svg += &poly(&geom::band(&pts, sec.kerb_offset(0), sec.kerb_offset(1)), "#555");
        if sec.median_width > 0.0 {
            let m = sec.median_width * 0.5;
            svg += &poly(&geom::band(&pts, m, m), if sec.median == Median::Grass { "#8fbf6a" } else { "#aaa" });
        }
    }
    svg += &poly(&w.design.layout.junctions[0].outline, "#666");
    for p in &w.design.paths {
        svg += &poly(&geom::band(&p.pts, p.width * 0.5, p.width * 0.5), "#e0c890");
    }
    for z in &w.design.zebras {
        let (x, y) = tx(z.at);
        svg += &format!("<circle cx=\"{x}\" cy=\"{y}\" r=\"10\" fill=\"none\" stroke=\"white\" stroke-width=\"3\"/>\n");
    }
    for p in &ps {
        let (x, y) = tx(p.at);
        match p.kind {
            PropKind::Tree => svg += &format!("<circle cx=\"{x}\" cy=\"{y}\" r=\"{}\" fill=\"{}\" fill-opacity=\"0.8\"/>\n", 6.0 * p.scale, if p.mapped { "#1d6b2a" } else { "#2f9e44" }),
            _ => {
                let (ex, ey) = tx(p.at + geom::dir(p.heading) * 2.5);
                let c = match p.kind {
                    PropKind::Lamp if p.mapped => "#ff8800",
                    PropKind::Lamp => "#ffd43b",
                    _ => "#d6336c",
                };
                svg += &format!("<line x1=\"{x}\" y1=\"{y}\" x2=\"{ex}\" y2=\"{ey}\" stroke=\"{c}\" stroke-width=\"2\"/><circle cx=\"{x}\" cy=\"{y}\" r=\"3\" fill=\"{c}\" stroke=\"black\" stroke-width=\"0.7\"/>\n");
            }
        }
    }
    svg += "</svg>\n";
    let path = std::path::Path::new(&dir).join("props.svg");
    std::fs::write(&path, svg).unwrap();
}

#[test]
fn odd_designs_do_not_panic() {
    let mut w = world();
    // an empty design with OSM points
    let empty = Design::default();
    let ps = props::street_props(&empty, &w.input);
    assert!(ps.iter().all(|p| p.street.is_none()));
    let _ = Keepout::of_design(&empty);
    // a street of no length, a junction with no outline, a path of one point
    w.design.streets[1].segs = vec![Seg::straight(V2::ZERO, 0.0, 0.0)];
    w.design.layout.junctions[0].outline.clear();
    w.design.paths.push(DPath { pts: vec![V2::ZERO], kind: Kind::Footway, width: 2.0, layer: 0, bridge: false, tunnel: false, way: 1 });
    w.design.zebras.push(Zebra { street: 99, along: 5.0, at: V2::ZERO });
    let _ = props::street_props(&w.design, &w.input);
    let _ = Keepout::of_design(&w.design);
}
