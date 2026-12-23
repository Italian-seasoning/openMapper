//! Stage C: cross-sections and styles, on hand-made streets.

use std::collections::BTreeSet;

use openmapper_roadnet::geom::V2;
use openmapper_roadnet::input::{Region, Tags};
use openmapper_roadnet::section::{self, lane_range, min_roadway, style_catalogue, style_named, Line, Median, Section, StyleClass};
use openmapper_roadnet::streets::{Ring, Sidewalk, Street, StreetNet};
use openmapper_roadnet::topo::Kind;

const REGIONS: [Region; 6] = [Region::PostSoviet, Region::CentralEurope, Region::SouthernEurope, Region::British, Region::NorthAmerica, Region::Generic];
const ROADS: [Kind; 11] = [
    Kind::Motorway,
    Kind::Trunk,
    Kind::Primary,
    Kind::Secondary,
    Kind::Tertiary,
    Kind::Unclassified,
    Kind::Residential,
    Kind::LivingStreet,
    Kind::Service,
    Kind::Track,
    Kind::Busway,
];

/// Puts a street's axis somewhere of its own (streets laid on one another are squeezed).
fn at(mut s: Street, x: f64, y: f64) -> Street {
    s.axis = vec![V2::new(x, y), V2::new(x, y + 100.0)];
    s
}

/// The one place a test street is made (fix it here when `Street` gains fields).
fn street(kind: Kind, name: &str, way: i64) -> Street {
    Street {
        from: 0,
        to: 1,
        axis: vec![V2::new(0.0, 0.0), V2::new(0.0, 100.0)],
        kind,
        link: false,
        oneway: kind == Kind::Motorway,
        divided: None,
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
        name: name.to_string(),
        ways: vec![way],
        tags: Tags::new(),
    }
}

fn net_of(streets: Vec<Street>) -> StreetNet {
    StreetNet { streets, ..Default::default() }
}

fn one(s: Street, region: Region, seed: u64) -> Section {
    let net = net_of(vec![s.clone()]);
    section::section_for(&net, 0, &s, region, seed)
}

fn check_width(s: &Street, sec: &Section, ctx: &str) {
    let (lo, _) = lane_range(s.kind, Region::Generic);
    assert!(sec.lane_width + 1e-9 >= lo, "{ctx}: lane {} < {lo}", sec.lane_width);
    let (min2, min1) = min_roadway(s.kind);
    let divided = sec.median != Median::None && s.divided.is_some();
    if divided {
        // Each carriageway.
        let per = sec.lanes_fwd.min(sec.lanes_back) as f64 * sec.lane_width + sec.sides[0].shoulder.min(sec.sides[1].shoulder);
        assert!(per + 0.5 + 1e-9 >= min1, "{ctx}: carriageway {per}");
    } else {
        let road = sec.roadway_width() - sec.median_width;
        let min = if sec.lanes_back == 0 { min1 } else { min2 };
        assert!(road + 1e-9 >= min, "{ctx}: roadway {road} < {min}");
    }
    assert!(sec.total_width().is_finite() && sec.total_width() > 0.0, "{ctx}");
    assert!(style_named(&sec.style).is_some(), "{ctx}: unknown style {}", sec.style);
}

#[test]
fn every_kind_and_region_is_wide_enough() {
    let mut n = 0;
    for region in REGIONS {
        for kind in ROADS {
            for link in [false, true] {
                for oneway in [false, true] {
                    for divided in [None, Some(8.0), Some(20.0)] {
                        for name in ["", "Lenina", "Hauptstraße", "Main Street", "Rue de la Paix"] {
                            for seed in [0u64, 7, 12345] {
                                let mut s = street(kind, name, 1000 + n as i64);
                                s.link = link;
                                s.oneway = oneway || kind == Kind::Motorway;
                                s.divided = divided;
                                let sec = one(s.clone(), region, seed);
                                check_width(&s, &sec, &format!("{region:?} {kind:?} link={link} oneway={oneway} div={divided:?} '{name}'"));
                                if s.oneway && s.divided.is_none() {
                                    assert_eq!(sec.lanes_back, 0);
                                }
                                n += 1;
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(n > 1000);
}

#[test]
fn residential_streets_are_not_paths() {
    for region in REGIONS {
        for i in 0..40 {
            let s = street(Kind::Residential, &format!("Street {i}"), i);
            let sec = one(s, region, 3);
            assert!(sec.roadway_width() >= 6.0, "{region:?}: {}", sec.roadway_width());
            assert!(sec.lane_width >= 3.0);
        }
    }
}

#[test]
fn main_roads_are_wide() {
    let mut s = street(Kind::Primary, "Leninsky prospekt", 1);
    s.divided = Some(25.0);
    let sec = one(s, Region::PostSoviet, 1);
    assert_eq!((sec.lanes_fwd, sec.lanes_back), (3, 3));
    assert!(sec.lane_width >= 3.5);
    assert!(sec.roadway_width() > 25.0);
    let s = street(Kind::Secondary, "Tverskaya", 2);
    let sec = one(s, Region::PostSoviet, 1);
    assert_eq!((sec.lanes_fwd, sec.lanes_back), (2, 2));
    assert!(sec.roadway_width() >= 14.0);
}

#[test]
fn tags_take_precedence() {
    for region in REGIONS {
        // lanes beat everything.
        let mut s = street(Kind::Residential, "A", 1);
        s.lanes = Some((2, 2));
        s.width = Some(5.0);
        let sec = one(s, region, 0);
        assert_eq!((sec.lanes_fwd, sec.lanes_back), (2, 2), "{region:?}");

        // lanes:forward/backward asymmetric.
        let mut s = street(Kind::Primary, "B", 2);
        s.lanes = Some((2, 1));
        let sec = one(s, region, 0);
        assert_eq!((sec.lanes_fwd, sec.lanes_back), (2, 1), "{region:?}");

        // width beats the usual lanes (but never more than the kind has, +1 on main roads).
        let mut s = street(Kind::Primary, "C", 3);
        s.width = Some(22.0);
        let sec = one(s, region, 0);
        assert!(sec.lanes_fwd >= 2 && sec.lanes_fwd <= 3, "{region:?}: {:?}", sec);
        assert!((sec.roadway_width() - 22.0).abs() < 2.5, "{region:?}: {}", sec.roadway_width());
        let mut s = street(Kind::Residential, "D", 4);
        s.width = Some(30.0);
        let sec = one(s, region, 0);
        assert_eq!((sec.lanes_fwd, sec.lanes_back), (1, 1), "{region:?}");
        // A narrow width tag never makes the road narrower than its kind.
        let mut s = street(Kind::Secondary, "E", 5);
        s.width = Some(4.0);
        let sec = one(s, region, 0);
        assert!(sec.roadway_width() >= 7.0);

        // Sidewalks.
        let mut s = street(Kind::Residential, "F", 6);
        s.sidewalk = [Sidewalk::No, Sidewalk::Yes(Some(2.7))];
        let sec = one(s, region, 0);
        assert_eq!(sec.sides[0].sidewalk, 0.0);
        assert!((sec.sides[1].sidewalk - 2.7).abs() < 0.03);
        let mut s = street(Kind::Service, "G", 7);
        s.sidewalk = [Sidewalk::Yes(None), Sidewalk::Yes(None)];
        let sec = one(s, region, 0);
        assert!(sec.sides[0].sidewalk > 0.9 && sec.sides[1].sidewalk > 0.9);

        // Surface.
        let mut s = street(Kind::Residential, "H", 8);
        s.surface = "sett".into();
        let sec = one(s, region, 0);
        assert_eq!(sec.surface, section::Surface::Sett);
        assert_eq!(sec.markings, section::Markings::default());

        // lane_markings=no.
        let mut s = street(Kind::Primary, "I", 9);
        s.tags.insert("lane_markings".into(), "no".into());
        assert_eq!(one(s, region, 0).markings, section::Markings::default());
    }
}

#[test]
fn deterministic() {
    for region in REGIONS {
        for i in 0..20 {
            let s = street(ROADS[i % ROADS.len()], &format!("N{i}"), i as i64);
            assert_eq!(one(s.clone(), region, 99), one(s, region, 99));
        }
    }
    // Via `sections` too.
    let streets: Vec<Street> = (0..30).map(|i| at(street(ROADS[i % ROADS.len()], &format!("S{}", i % 7), i as i64), i as f64 * 200.0, 0.0)).collect();
    let net = net_of(streets);
    let input = openmapper_roadnet::Input { region: Region::CentralEurope, seed: 5, ..Default::default() };
    let a = section::sections(&net, &input);
    let b = section::sections(&net, &input);
    assert_eq!(a, b);
    for (i, s) in net.streets.iter().enumerate() {
        assert_eq!(a[i], section::section_for(&net, i, s, input.region, input.seed));
    }
}

#[test]
fn one_name_one_section() {
    for region in REGIONS {
        for seed in [0u64, 1, 2] {
            // Five pieces of one street: different ways, directions, measured widths.
            let mut pieces = Vec::new();
            for i in 0..5 {
                let mut s = at(street(Kind::Residential, "Ulitsa Gagarina", 500 + i), 0.0, i as f64 * 100.0);
                if i % 2 == 1 {
                    s.axis.reverse();
                }
                s.width = if i < 3 { Some(7.5 + i as f64 * 0.3) } else { None };
                pieces.push(s);
            }
            let net = net_of(pieces);
            let input = openmapper_roadnet::Input { region, seed, ..Default::default() };
            let secs = section::sections(&net, &input);
            for s in &secs[1..] {
                assert_eq!(s, &secs[0], "{region:?}");
            }
            // A divided street measured at different distances on its pieces.
            let mut pieces = Vec::new();
            for i in 0..4 {
                let mut s = at(street(Kind::Primary, "Prospekt Mira", 900 + i), 1000.0, i as f64 * 100.0);
                s.divided = Some(18.0 + i as f64);
                pieces.push(s);
            }
            // The same name on a different kind may look different but is a section too.
            let mut other = at(street(Kind::Primary, "Prospekt Mira", 999), 1000.0, 400.0);
            other.lanes = Some((4, 4));
            other.divided = Some(30.0);
            pieces.push(other);
            let net = net_of(pieces);
            let secs = section::sections(&net, &input);
            for s in &secs[1..4] {
                assert_eq!(s, &secs[0], "{region:?}");
            }
            // Tagged lanes change lanes, not the style.
            assert_eq!(secs[4].style, secs[0].style);
            assert_eq!(secs[4].lanes_fwd, 4);
        }
    }
}

#[test]
fn streets_vary() {
    for region in REGIONS {
        for (kind, want) in [(Kind::Residential, 3), (Kind::Primary, 3), (Kind::Service, 3)] {
            let mut styles = BTreeSet::new();
            let mut widths = BTreeSet::new();
            for i in 0..50 {
                let sec = one(street(kind, &format!("Street number {i}"), i), region, 2024);
                styles.insert(sec.style.clone());
                widths.insert((sec.total_width() * 4.0).round() as i64);
            }
            assert!(styles.len() >= want, "{region:?} {kind:?}: {styles:?}");
            assert!(widths.len() >= 3, "{region:?} {kind:?}: {widths:?}");
        }
    }
}

#[test]
fn the_seed_changes_the_look() {
    let names: Vec<String> = (0..30).map(|i| format!("Rue {i}")).collect();
    let a: Vec<String> = names.iter().enumerate().map(|(i, n)| one(street(Kind::Residential, n, i as i64), Region::SouthernEurope, 1).style).collect();
    let b: Vec<String> = names.iter().enumerate().map(|(i, n)| one(street(Kind::Residential, n, i as i64), Region::SouthernEurope, 2).style).collect();
    assert_ne!(a, b);
}

#[test]
fn divided_medians() {
    for region in REGIONS {
        // Wide apart: a grass median (or the style's kerbed one turned grass when it is this wide).
        let mut s = street(Kind::Primary, "Wide", 1);
        s.divided = Some(30.0);
        s.lanes = Some((2, 2));
        let sec = one(s, region, 0);
        assert_eq!(sec.median, Median::Grass, "{region:?}");
        assert!((sec.median_width - (30.0 - 2.0 * sec.lane_width)).abs() < 0.06, "{region:?}: {}", sec.median_width);
        assert_eq!(sec.markings.centre, Line::None);

        // Close: kerbed (≥ 1 m).
        let mut s = street(Kind::Primary, "Close", 2);
        s.divided = Some(9.5);
        s.lanes = Some((2, 2));
        let sec = one(s, region, 0);
        assert_eq!(sec.median, Median::Kerbed, "{region:?}");
        assert!(sec.median_width >= 1.0 && sec.median_width < 3.0);

        // Too close for anything raised: painted.
        let mut s = street(Kind::Primary, "Too close", 3);
        s.divided = Some(7.0);
        s.lanes = Some((2, 2));
        let sec = one(s, region, 0);
        assert_eq!(sec.median, Median::Painted, "{region:?}");
        assert!(sec.median_width >= 0.5 && sec.median_width <= 3.0);

        // Untagged lanes give way to the median OSM measured.
        let mut s = street(Kind::Trunk, "Untagged", 4);
        s.divided = Some(9.0);
        let sec = one(s, region, 0);
        assert!(sec.median_width >= 1.0, "{region:?}: {sec:?}");

        // A grass median is never under 3 m, a kerbed one never under 1 m.
        for d in [5.0, 6.0, 8.0, 10.0, 12.0, 15.0, 25.0, 39.0] {
            for i in 0..10 {
                let mut s = street(Kind::Secondary, &format!("M{i}"), i);
                s.divided = Some(d);
                let sec = one(s, region, 0);
                match sec.median {
                    Median::Grass => assert!(sec.median_width >= 3.0),
                    Median::Kerbed => assert!(sec.median_width >= 1.0),
                    Median::Painted => assert!(sec.median_width >= 0.5),
                    Median::None => panic!("divided without a median"),
                }
            }
        }
    }
}

#[test]
fn rings() {
    for region in REGIONS {
        for (radius, lanes, want_lanes, want_lw) in [(10.0, 0u8, 1u8, 4.5), (16.0, 0, 1, 4.5), (25.0, 0, 2, 4.0), (40.0, 3, 3, 4.0)] {
            let mut s = street(Kind::Primary, "Ploshchad", 1);
            // Anticlockwise round a centre at (10, 0): the island on the left.
            s.axis = vec![V2::new(radius + 10.0, 0.0), V2::new(10.0, radius), V2::new(10.0 - radius, 0.0)];
            s.oneway = true;
            s.ring = Some(0);
            let ring = Ring { centre: V2::new(10.0, 0.0), radius, lanes, kind: Kind::Primary, node: 2, ways: vec![1] };
            let net = StreetNet { streets: vec![s.clone()], rings: vec![ring], ..Default::default() };
            let sec = section::section_for(&net, 0, &s, region, 0);
            assert_eq!((sec.lanes_fwd, sec.lanes_back), (want_lanes, 0), "{region:?} r={radius}");
            assert_eq!(sec.lane_width, want_lw);
            assert_eq!(sec.markings.centre, Line::None);
            assert_eq!(sec.median, Median::None);
            assert!(sec.sides[0].kerb > 0.0 && sec.sides[1].kerb > 0.0);
            assert_eq!(sec.sides[0].sidewalk, 0.0, "island side");
            assert!(sec.sides[1].sidewalk > 0.0, "outer side");
            assert_eq!(style_named(&sec.style).unwrap().class, StyleClass::Ring);
            if radius < 20.0 {
                assert!(sec.roadway_width() >= 4.5 && sec.roadway_width() <= 5.5);
            }
            // Clockwise: the island on the right.
            let mut s2 = s.clone();
            s2.axis.reverse();
            let net = StreetNet { streets: vec![s2.clone()], rings: net.rings.clone(), ..Default::default() };
            let sec = section::section_for(&net, 0, &s2, region, 0);
            assert_eq!(sec.sides[1].sidewalk, 0.0);
            assert!(sec.sides[0].sidewalk > 0.0);
        }
    }
}

#[test]
fn markings_by_class_and_region() {
    for region in REGIONS {
        for i in 0..20 {
            let sec = one(street(Kind::Service, &format!("Yard {i}"), i), region, 0);
            assert_eq!(sec.markings, section::Markings::default());
            let sec = one(street(Kind::LivingStreet, &format!("Living {i}"), i), region, 0);
            assert_eq!(sec.markings, section::Markings::default());
            let sec = one(street(Kind::Tertiary, &format!("Tertiary {i}"), i), region, 0);
            if matches!(sec.surface, section::Surface::Asphalt | section::Surface::AsphaltWorn) {
                assert_ne!(sec.markings.centre, Line::None, "{region:?}");
            }
            let mut s = street(Kind::Primary, &format!("Main {i}"), i);
            s.lanes = Some((1, 1));
            let sec = one(s, region, 0);
            assert_ne!(sec.markings.centre, Line::None, "{region:?}");
            assert_eq!(sec.markings.yellow_centre, region == Region::NorthAmerica);
            assert_eq!(sec.markings.lanes, Line::None);
            let mut s = street(Kind::Primary, &format!("Wide {i}"), i);
            s.lanes = Some((3, 3));
            let sec = one(s, region, 0);
            assert_eq!(sec.markings.lanes, Line::Dashed);
            let mut s = street(Kind::Motorway, &format!("M{i}"), i);
            s.divided = Some(20.0);
            s.oneway = false;
            let sec = one(s, region, 0);
            assert_ne!(sec.markings.edges, Line::None, "{region:?}");
            assert_eq!(sec.sides[0].sidewalk + sec.sides[1].sidewalk, 0.0);
            assert_eq!(sec.sides[0].kerb, 0.0);
        }
    }
}

#[test]
fn catalogue_covers_every_region() {
    let mut names = BTreeSet::new();
    for region in REGIONS {
        let cat = style_catalogue(region);
        for class in StyleClass::ALL {
            let n = cat.iter().filter(|s| s.class == class).count();
            let want = if matches!(class, StyleClass::Main | StyleClass::Street | StyleClass::Service) { 3 } else { 1 };
            assert!(n >= want, "{region:?} {class:?}: {n}");
        }
        for s in &cat {
            assert!(names.insert(s.name), "duplicate style {}", s.name);
            assert!(!s.about.is_empty());
            assert!(s.weight > 0.0);
            assert!(s.verge.0 <= s.verge.1 && s.sidewalk.0 <= s.sidewalk.1);
            if s.trees {
                assert!(s.verge.0 >= 1.5 || s.median == Median::Grass || s.verge.1 >= 1.5, "{}", s.name);
            }
        }
    }
}

#[test]
fn bad_data_does_not_panic() {
    for region in REGIONS {
        let mut s = street(Kind::Footway, "", 1);
        s.width = Some(f64::NAN);
        s.lanes = Some((0, 0));
        s.divided = Some(f64::NAN);
        s.maxspeed = Some(f64::INFINITY);
        s.axis.clear();
        s.ways.clear();
        let sec = one(s, region, 0);
        assert!(sec.total_width().is_finite());
        let mut s = street(Kind::Residential, "X", 2);
        s.lanes = Some((40, 0));
        s.width = Some(-3.0);
        s.sidewalk = [Sidewalk::Yes(Some(f64::NAN)), Sidewalk::Yes(Some(80.0))];
        let sec = one(s, region, 0);
        assert!(sec.total_width().is_finite() && sec.total_width() < 60.0, "{sec:?}");
        // A ring index out of range.
        let mut s = street(Kind::Primary, "Y", 3);
        s.ring = Some(5);
        let sec = one(s, region, 0);
        assert!(sec.total_width().is_finite());
    }
}

#[test]
fn print_catalogue() {
    for region in REGIONS {
        for s in style_catalogue(region) {
            eprintln!("{:?} {:?} {:<28} {}", region, s.class, s.name, s.about);
        }
    }
}

#[test]
fn print_examples() {
    for region in REGIONS {
        for kind in ROADS {
            for i in 0..3 {
                let mut s = street(kind, &format!("Example {i}"), i);
                if kind == Kind::Primary && i == 2 {
                    s.divided = Some(22.0);
                }
                let sec = one(s, region, 11);
                let sd = &sec.sides[1];
                eprintln!(
                    "{:<14} {:<12} {:<28} {}+{} x{:.2} med {:?} {:.1} sh {:.2}/{:.2} kerb {:.2} verge {:.2} walk {:.2}/{:.2} road {:.1} total {:.1} {:?}",
                    format!("{region:?}"), format!("{kind:?}"), sec.style, sec.lanes_fwd, sec.lanes_back, sec.lane_width, sec.median, sec.median_width,
                    sec.sides[0].shoulder, sd.shoulder, sd.kerb, sd.verge, sec.sides[0].sidewalk, sd.sidewalk, sec.roadway_width(), sec.total_width(), sec.markings.centre
                );
            }
        }
    }
}

#[test]
fn squeeze_parts_side_by_side_streets() {
    for region in REGIONS {
        // Two residential streets 14 m apart (axis to axis), running side by side: their
        // facing sides give way (verges, then the smaller's sidewalk...), the far sides stay.
        let a = at(street(Kind::Residential, "Left", 1), 0.0, 0.0);
        let mut b = at(street(Kind::Tertiary, "Right", 2), 14.0, 0.0);
        b.axis.reverse();
        let net = net_of(vec![a.clone(), b.clone()]);
        let input = openmapper_roadnet::Input { region, seed: 3, ..Default::default() };
        let (secs, _) = section::sections_noted(&net, &input);
        let alone_a = one(a.clone(), region, 3);
        let alone_b = one(b.clone(), region, 3);
        // a's right faces b; b runs the other way, so b's right faces a too.
        assert!(secs[0].half_width(1) + secs[1].half_width(1) <= 14.0 + 1e-6, "{region:?}: {:?} {:?}", secs[0], secs[1]);
        assert_eq!(secs[0].sides[0], alone_a.sides[0], "{region:?}: far side kept");
        assert_eq!(secs[1].sides[0], alone_b.sides[0], "{region:?}: far side kept");
        // Lanes stay real.
        assert!(secs[0].lane_width >= 2.9 && secs[1].lane_width >= 3.0);
        // The same from either order: both agree, deterministic.
        let net2 = net_of(vec![b.clone(), a.clone()]);
        let (secs2, _) = section::sections_noted(&net2, &input);
        assert_eq!(secs2[0], secs[1]);
        assert_eq!(secs2[1], secs[0]);

        // Far apart: untouched.
        let c = at(street(Kind::Residential, "Left", 1), 0.0, 0.0);
        let d = at(street(Kind::Tertiary, "Right", 2), 60.0, 0.0);
        let (secs, notes) = section::sections_noted(&net_of(vec![c.clone(), d]), &input);
        assert_eq!(secs[0], one(c, region, 3));
        assert!(notes.iter().all(|n| !n.contains("corridor")));

        // Crossing at a right angle: untouched (the junction parts them).
        let e = at(street(Kind::Residential, "Left", 1), 0.0, 0.0);
        let mut f = street(Kind::Residential, "Cross", 3);
        f.axis = vec![V2::new(-50.0, 50.0), V2::new(50.0, 50.0)];
        let (secs, _) = section::sections_noted(&net_of(vec![e.clone(), f]), &input);
        assert_eq!(secs[0], one(e, region, 3));

        // One corridor (axes 1 m apart): noted, roadways kept at their kinds' least.
        let g = at(street(Kind::Residential, "One", 4), 0.0, 0.0);
        let h = at(street(Kind::Residential, "Two", 5), 1.0, 0.0);
        let (secs, notes) = section::sections_noted(&net_of(vec![g, h]), &input);
        assert!(notes.iter().any(|n| n.contains("corridor")), "{region:?}: {notes:?}");
        for s in &secs {
            assert!(s.roadway_width() >= 6.0 - 1e-6, "{region:?}: {s:?}");
        }

        // A sidewalk shared by two close streets is kept by the bigger one.
        let mut p = at(street(Kind::Primary, "Big", 6), 0.0, 0.0);
        p.sidewalk = [Sidewalk::Yes(Some(3.0)); 2];
        let mut q = at(street(Kind::Residential, "Small", 7), 0.0, 0.0);
        q.sidewalk = [Sidewalk::Yes(Some(2.0)); 2];
        let pw = one(p.clone(), region, 3);
        let qw = one(q.clone(), region, 3);
        let gap = pw.kerb_offset(1) + qw.kerb_offset(0) + 3.5;
        let q = at(q, gap, 0.0);
        let (secs, _) = section::sections_noted(&net_of(vec![p, q]), &input);
        assert!(secs[0].sides[1].sidewalk > 0.0, "{region:?}: the big street keeps its sidewalk {:?}", secs[0]);
        assert_eq!(secs[1].sides[0].sidewalk, 0.0, "{region:?}: the small street's goes {:?}", secs[1]);
    }
}

#[test]
fn bare_roads_and_one_way_minor_roads() {
    for region in REGIONS {
        for i in 0..10 {
            for (kind, link) in [(Kind::Trunk, false), (Kind::Motorway, false), (Kind::Primary, true), (Kind::Residential, true)] {
                let mut s = street(kind, &format!("Bare {i}"), i);
                s.link = link;
                let sec = one(s.clone(), region, 1);
                for side in sec.sides {
                    assert_eq!((side.sidewalk, side.verge), (0.0, 0.0), "{region:?} {kind:?} link={link}");
                }
                s.sidewalk = [Sidewalk::Yes(Some(2.0)), Sidewalk::Unknown];
                let sec = one(s, region, 1);
                assert!(sec.sides[0].sidewalk > 1.9 && sec.sides[1].sidewalk == 0.0);
            }
            for kind in [Kind::Residential, Kind::Service, Kind::LivingStreet, Kind::Busway, Kind::Unclassified] {
                let mut s = street(kind, &format!("One way {i}"), i);
                s.oneway = true;
                let sec = one(s, region, 1);
                assert_eq!((sec.lanes_fwd, sec.lanes_back), (1, 0));
                let parking_style = section::style_named(&sec.style).is_some_and(|st| st.parking > 0.0);
                let most = if kind == Kind::Busway { 4.6 } else if parking_style { 6.6 } else { 4.6 };
                assert!(sec.roadway_width() <= most + 1e-9, "{region:?} {kind:?}: {:.2} {}", sec.roadway_width(), sec.style);
            }
            for kind in ROADS {
                let sec = one(street(kind, &format!("Cap {i}"), i), region, 1);
                for side in sec.sides {
                    assert!(side.outside() <= section::OUTSIDE_CAP + 1e-9);
                }
            }
        }
    }
}
