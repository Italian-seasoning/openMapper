//! Stage D on the real OSM extracts (skipped without them): every junction's object plan
//! builds (no problems, its roadway cuts into triangles), and every laid street has its two
//! end frames in order along it, at least `MIN_ROOM` apart, with each arm pointing along the
//! street out of its junction.

use openmapper_roadnet::geom::{self, V2};
use openmapper_roadnet::junction::{self, EndAt, Layout};
use openmapper_roadnet::streets::StreetNet;
use openmapper_roadnet::check::IssueKind;
use openmapper_roadnet::{design, section, streets, topo, Options};

const MIN_ROOM: f64 = 4.0;
/// Per extract, what the whole design still shows of junctions not fitting their streets:
/// (streets left out for ends the wrong way round, streets running into a junction they are
/// no arm of, junctions overlapping). May only go down.
const KNOWN_DESIGN: &[(&str, [usize; 3])] = &[("evry", [0, 0, 2]), ("milton", [0, 0, 0]), ("mkad", [0, 2, 0]), ("moscow", [0, 0, 0]), ("spandau", [0, 0, 0])];

/// Streets per extract that still do not fit (two junctions neither shrinkable apart nor
/// buildable as one, streets bending hard right by a junction): may only go down.
const KNOWN: &[(&str, usize)] = &[("evry", 11), ("milton", 4), ("mkad", 2), ("moscow", 2), ("spandau", 5)];
const MAX_TURN: f64 = 25.0;

fn along_line(axis: &[V2], p: V2) -> f64 {
    let len = geom::length(axis);
    let (t, _) = geom::project(axis, p);
    if t <= 1e-6 {
        let (q, d) = geom::point_at(axis, 0.0);
        (p - q).dot(d).min(0.0)
    } else if t >= len - 1e-6 {
        let (q, d) = geom::point_at(axis, len);
        len + (p - q).dot(d).max(0.0)
    } else {
        t
    }
}

fn way_at(axis: &[V2], t: f64) -> f64 {
    let len = geom::length(axis);
    let t = t.clamp(0.0, len);
    let (p, q) = (geom::point_at(axis, (t - 8.0).max(0.0)).0, geom::point_at(axis, (t + 8.0).min(len)).0);
    geom::heading_of(q - p)
}

/// What is wrong with the street's ends: frames out of order or too close, arms pointing off.
fn street_faults(net: &StreetNet, l: &Layout) -> Vec<String> {
    let mut out = Vec::new();
    for (si, st) in net.streets.iter().enumerate() {
        if st.ring.is_some() || l.absorbed.contains(&si) || st.axis.len() < 2 {
            continue;
        }
        let len = geom::length(&st.axis);
        let mut along = [0.0, len];
        for e in 0..2 {
            if let EndAt::Junction { junction, arm } = l.ends[si][e] {
                let j = &l.junctions[junction];
                let a = &j.arms[arm];
                let at = a.end_frame(j.centre).at;
                let t = along_line(&st.axis, at);
                along[e] = t;
                let want = if e == 1 { geom::norm_deg(a.heading + 180.0) } else { a.heading };
                let off = geom::turn(way_at(&st.axis, t), want).abs();
                if off > MAX_TURN {
                    out.push(format!("street {si} ({:?}, {len:.0} m): arm J{junction}/{arm} points {off:.0}° off the street", st.kind));
                }
            }
        }
        let any = l.ends[si].iter().any(|e| matches!(e, EndAt::Junction { .. }));
        if any && along[1] - along[0] < MIN_ROOM - 1e-6 {
            let info: Vec<String> = l.ends[si].iter().map(|e| match e {
                EndAt::Junction { junction, arm } => {
                    let j = &l.junctions[*junction];
                    let a = &j.arms[*arm];
                    format!("J{junction}/{arm} {:?} reach {:.1} need {:.1} corner {:.1}", j.kind, a.reach, a.need, a.corner)
                }
                x => format!("{x:?}"),
            }).collect();
            out.push(format!("street {si} ({:?}, {len:.0} m): {:.1} m between its end frames along [{:.1}, {:.1}] {}", st.kind, along[1] - along[0], along[0], along[1], info.join(" | ")));
        }
    }
    out
}

#[test]
fn real_junctions_build_and_streets_fit_between_them() {
    let mut bad = Vec::new();
    for name in openmapper_roadnet::fixture::names() {
        let Some(input) = openmapper_roadnet::fixture::load(&name, 450.0) else { continue };
        let g = topo::build(&input);
        let net = streets::build(&g, &input);
        let sections = section::sections(&net, &input);
        let l = junction::layout(&net, &sections, &input);
        let mut plans = 0;
        for (ji, j) in l.junctions.iter().enumerate() {
            let p = junction::testing::plan_problems(j, input.left_hand);
            if !p.is_empty() {
                plans += 1;
                bad.push(format!("{name}: junction {ji} {:?} at ({:.0}, {:.0}): {p:?}", j.kind, j.centre.x, j.centre.y));
            }
        }
        let faults = street_faults(&net, &l);
        println!("{name}: {} junctions, {} streets: {plans} plans failing, {} streets not fitting", l.junctions.len(), net.streets.len(), faults.len());
        for f in &faults {
            println!("  {name}: {f}");
        }
        // the whole design: no street lost, none running into a junction, none overlapping
        let d = design(&input, &Options { paths: false, props: false });
        let laid: std::collections::BTreeSet<usize> = d.streets.iter().map(|s| s.street).collect();
        let dropped: Vec<usize> = (0..d.net.streets.len()).filter(|si| d.net.streets[*si].ring.is_none() && !d.layout.absorbed.contains(si) && !laid.contains(si)).collect();
        let into: Vec<&str> = d.issues.iter().filter(|i| i.kind == IssueKind::Overlap && i.detail.contains("runs into junction")).map(|i| i.detail.as_str()).collect();
        let over: Vec<&str> = d.issues.iter().filter(|i| i.kind == IssueKind::JunctionsOverlap).map(|i| i.detail.as_str()).collect();
        println!("{name}: design: {} streets dropped {dropped:?}, {} running into junctions, {} junction overlaps", dropped.len(), into.len(), over.len());
        for x in into.iter().chain(&over) {
            println!("  {name}: {x}");
        }
        let kd = KNOWN_DESIGN.iter().find(|k| k.0 == name).map_or([0; 3], |k| k.1);
        for (what, n, k) in [("streets dropped", dropped.len(), kd[0]), ("streets running into junctions", into.len(), kd[1]), ("junction overlaps", over.len(), kd[2])] {
            if n > k {
                bad.push(format!("{name}: {n} {what} (known {k})"));
            }
        }
        let known = KNOWN.iter().find(|k| k.0 == name).map_or(0, |k| k.1);
        if faults.len() > known {
            bad.push(format!("{name}: {} streets not fitting (known {known})", faults.len()));
        }
    }
    for b in &bad {
        println!("  {b}");
    }
    assert!(bad.is_empty(), "{} faults", bad.len());
}
