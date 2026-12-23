//! Stage D's guarantees on hand-made networks (see `junction_scenarios`), and pictures of
//! them (`target/junction-svg/*.svg`) for looking at.

mod junction_scenarios;

use junction_scenarios as sc;
use openmapper_roadnet::geom::{self, Bbox, V2};
use openmapper_roadnet::junction::{self, ArmKit, Control, EndAt, Junction, JunctionKind, Layout};
use openmapper_roadnet::streets::StreetNet;

fn lay(n: &sc::Net) -> Layout {
    junction::layout(&n.net, &n.sections, &n.input)
}

/// A rectangle along an arm from `from` to `to` out, its band's width.
fn band(j: &Junction, k: usize, from: f64, to: f64) -> Vec<V2> {
    let a = &j.arms[k];
    let (l, r) = (a.section.half_width(0), a.section.half_width(1));
    vec![j.centre + a.at(from, -l), j.centre + a.at(to, -l), j.centre + a.at(to, r), j.centre + a.at(from, r)]
}

/// Every guarantee of the stage; the problems found.
pub fn guarantees(net: &StreetNet, l: &Layout) -> Vec<String> {
    let mut bad = Vec::new();
    assert_eq!(l.ends.len(), net.streets.len());
    for (s, st) in net.streets.iter().enumerate() {
        if st.ring.is_some() || l.absorbed.contains(&s) {
            continue;
        }
        for e in [false, true] {
            match l.ends[s][e as usize] {
                EndAt::Junction { junction, arm } => {
                    let a = &l.junctions[junction].arms[arm];
                    if a.street != s || a.at_end != e {
                        bad.push(format!("street {s} end {e}: arm {arm} of junction {junction} is not its"));
                    }
                }
                EndAt::Joined { street, at_end } => {
                    if l.ends[street][at_end as usize] != (EndAt::Joined { street: s, at_end: e }) {
                        bad.push(format!("street {s} end {e}: joined to {street} not back"));
                    }
                }
                _ => {}
            }
        }
        // between two junctions: at least 4 m between the arms' ends
        if let [EndAt::Junction { junction: ja, arm: ka }, EndAt::Junction { junction: jb, arm: kb }] = l.ends[s] {
            let used = |j: usize, k: usize| {
                let jj = &l.junctions[j];
                let a = &jj.arms[k];
                a.reach - (net.nodes[a.node].at - jj.centre).dot(geom::dir(a.heading))
            };
            let room = geom::length(&st.axis) - used(ja, ka) - used(jb, kb);
            if room < 4.0 - 1e-6 {
                bad.push(format!("street {s}: {room:.1} m between its arms' ends"));
            }
        }
    }
    for (ji, j) in l.junctions.iter().enumerate() {
        let n = j.arms.len();
        // arms sorted clockwise
        for k in 1..n {
            if geom::norm_deg(j.arms[k].heading) < geom::norm_deg(j.arms[k - 1].heading) - 1e-9 {
                bad.push(format!("junction {ji}: arms not clockwise"));
            }
        }
        for (k, a) in j.arms.iter().enumerate() {
            if a.reach < a.need + 1.0 - 1e-9 {
                bad.push(format!("junction {ji} arm {k}: reach {:.2} under the plan's need {:.2}", a.reach, a.need));
            }
            for m in k + 1..n {
                if openmapper_roadnet::junction::testing::rings_overlap(&band(j, k, a.reach, a.reach + 40.0), &band(j, m, j.arms[m].reach, j.arms[m].reach + 40.0)) {
                    bad.push(format!("junction {ji}: arms {k} and {m} overlap beyond their reach"));
                }
            }
        }
        for (ki, o) in l.junctions.iter().enumerate().skip(ji + 1) {
            if openmapper_roadnet::junction::testing::rings_overlap(&j.outline, &o.outline) {
                bad.push(format!("junctions {ji} and {ki} overlap"));
            }
        }
    }
    bad
}

/// The layout drawn: the OSM axes, the junction outlines, the arms' bands past their reach,
/// their end frames as arrows.
pub fn svg(net: &StreetNet, l: &Layout, view: Bbox) -> String {
    let s = if view.max.x - view.min.x > 300.0 { 2.0 } else { 4.0 };
    let w = (view.max.x - view.min.x) * s;
    let h = (view.max.y - view.min.y) * s;
    let p = |q: V2| format!("{:.1},{:.1}", (q.x - view.min.x) * s, (view.max.y - q.y) * s);
    let poly = |pts: &[V2]| pts.iter().map(|q| p(*q)).collect::<Vec<_>>().join(" ");
    let mut o = format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.0} {h:.0}\"><rect width=\"100%\" height=\"100%\" fill=\"white\"/>\n");
    for j in &l.junctions {
        o += &format!("<polygon points=\"{}\" fill=\"#c8c8c8\" stroke=\"#444\" stroke-width=\"1.5\"/>\n", poly(&j.outline));
        if let Some(r) = &j.ring {
            o += &format!("<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"{:.1}\" fill=\"#9c9\" stroke=\"#363\"/>\n", (j.centre.x - view.min.x) * s, (view.max.y - j.centre.y) * s, (r.radius - r.width) * s);
        }
        for (k, a) in j.arms.iter().enumerate() {
            let b = band(j, k, a.reach, a.reach + 25.0);
            o += &format!("<polygon points=\"{}\" fill=\"#8bf\" fill-opacity=\"0.35\" stroke=\"#36c\" stroke-width=\"1\"/>\n", poly(&b));
            // the roadway
            let (lk, rk) = (a.section.kerb_offset(0), a.section.kerb_offset(1));
            let rw = vec![j.centre + a.at(a.reach, -lk), j.centre + a.at(a.reach + 25.0, -lk), j.centre + a.at(a.reach + 25.0, rk), j.centre + a.at(a.reach, rk)];
            o += &format!("<polygon points=\"{}\" fill=\"#557\" fill-opacity=\"0.35\"/>\n", poly(&rw));
            let f = a.end_frame(j.centre);
            let tip = f.local(6.0, 0.0);
            o += &format!("<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-width=\"2.5\"/>\n", p(j.centre).split(',').next().unwrap(), p(j.centre).split(',').nth(1).unwrap(), p(f.at).split(',').next().unwrap(), p(f.at).split(',').nth(1).unwrap(), if a.major { "#c00" } else { "#060" });
            o += &format!("<polygon points=\"{} {} {}\" fill=\"#000\"/>\n", p(tip), p(f.local(0.0, -2.0)), p(f.local(0.0, 2.0)));
            let kit = match a.kit {
                ArmKit::Plain => "",
                ArmKit::Pocket => "P",
                ArmKit::Refuge => "R",
                ArmKit::Splitter => "S",
            };
            let lbl = f.local(10.0, 0.0);
            o += &format!("<text x=\"{}\" y=\"{}\" font-size=\"22\" fill=\"#000\">{k}{}{}{}{kit}</text>\n", p(lbl).split(',').next().unwrap(), p(lbl).split(',').nth(1).unwrap(), if a.crosswalk { "z" } else { "" }, if a.stop_line { "|" } else { "" }, if a.slip.is_some() { "~" } else { "" });
        }
        let c = j.centre;
        o += &format!("<text x=\"{}\" y=\"{}\" font-size=\"22\" fill=\"#a00\">{:?} {:?}</text>\n", p(c + V2::new(-15.0, -3.0)).split(',').next().unwrap(), p(c + V2::new(0.0, -3.0)).split(',').nth(1).unwrap(), j.kind, j.control);
    }
    for st in &net.streets {
        o += &format!("<polyline points=\"{}\" fill=\"none\" stroke=\"#f80\" stroke-width=\"1\"/>\n", poly(&st.axis));
    }
    o += "</svg>\n";
    o
}

fn write_svg(name: &str, n: &sc::Net, l: &Layout) {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("junction-svg");
    let _ = std::fs::create_dir_all(&dir);
    let mut pts: Vec<V2> = l.junctions.iter().flat_map(|j| j.outline.iter().copied()).collect();
    pts.extend(l.junctions.iter().map(|j| j.centre));
    let b = Bbox::of(&pts).grow(35.0);
    let _ = std::fs::write(dir.join(format!("{name}.svg")), svg(&n.net, l, b));
}

#[test]
fn every_scenario_keeps_the_guarantees() {
    for (name, n) in sc::all() {
        let l = lay(&n);
        write_svg(name, &n, &l);
        let bad = guarantees(&n.net, &l);
        eprintln!("{name}: {} junctions {:?}; notes {:?}", l.junctions.len(), l.junctions.iter().map(|j| (j.kind, j.control, j.arms.iter().map(|a| (a.heading.round(), (a.reach * 10.0).round() / 10.0, a.corner.round(), a.kit)).collect::<Vec<_>>())).collect::<Vec<_>>(), l.notes);
        assert!(bad.is_empty(), "{name}: {bad:#?}");
        // and the same again
        let again = lay(&n);
        assert_eq!(serde_json::to_string(&l).unwrap(), serde_json::to_string(&again).unwrap(), "{name}: not deterministic");
    }
}

#[test]
fn a_t_junction_has_its_main_road_straight_and_first() {
    let l = lay(&sc::t_junction());
    assert_eq!(l.junctions.len(), 1);
    let j = &l.junctions[0];
    assert_eq!(j.kind, JunctionKind::Plain);
    assert_eq!(j.control, Control::Priority);
    let hs: Vec<f64> = j.arms.iter().map(|a| a.heading).collect();
    // (the side street at 183° set square)
    assert!((hs[0] - 90.0).abs() < 1.0 && (geom::turn(hs[0], hs[1]) - 90.0).abs() < 1e-6 && (geom::turn(hs[0], hs[2]).abs() - 180.0).abs() < 1e-6, "{hs:?}");
    assert!(j.arms[0].major && j.arms[2].major && !j.arms[1].major);
    assert!(j.arms[1].stop_line && !j.arms[0].stop_line);
    // (main–street corners: 10 m)
    assert!((j.arms[0].corner - 10.0).abs() < 1e-6, "{}", j.arms[0].corner);
}

#[test]
fn two_ts_close_together_are_one_junction() {
    for same in [false, true] {
        let n = sc::two_ts(same);
        let l = lay(&n);
        assert_eq!(l.junctions.len(), 1, "same side {same}");
        let j = &l.junctions[0];
        assert_eq!(j.kind, JunctionKind::Complex);
        assert_eq!(j.arms.len(), 4);
        assert_eq!(j.nodes.len(), 2);
        assert_eq!(l.absorbed, vec![1]);
        // (the side streets keep their lines: shifted off the centre)
        assert!(j.arms.iter().filter(|a| a.shift.abs() > 1.0).count() >= 2, "{:?}", j.arms.iter().map(|a| a.shift).collect::<Vec<_>>());
    }
}

#[test]
fn a_skewed_crossing_with_signals_has_lights_and_crosswalks() {
    let l = lay(&sc::skewed_x());
    let j = &l.junctions[0];
    assert_eq!(j.control, Control::Lights);
    assert!(j.arms.iter().all(|a| a.stop_line && a.crosswalk));
}

#[test]
fn roundabouts_have_radial_arms_and_splitters() {
    for (r, hs, skew) in [(14.0, vec![0.0, 90.0, 180.0, 270.0], 0.0), (18.0, vec![10.0, 60.0, 170.0, 250.0, 290.0], 12.0)] {
        let n = sc::roundabout(r, &hs, skew);
        let l = lay(&n);
        assert_eq!(l.junctions.len(), 1);
        let j = &l.junctions[0];
        assert_eq!(j.kind, JunctionKind::Roundabout);
        assert_eq!(j.control, Control::Roundabout);
        let ring = j.ring.as_ref().unwrap();
        assert!((ring.radius - (r + ring.width / 2.0)).abs() < 1e-9);
        for a in &j.arms {
            assert_eq!(a.shift, 0.0);
            assert!(a.reach >= ring.radius + 3.0 - 1e-9);
            assert!(a.stop_line);
        }
        // (main and street arms two-way: splitter islands)
        assert!(j.arms.iter().all(|a| a.kit == ArmKit::Splitter));
        assert!(l.notes.is_empty(), "{:?}", l.notes);
    }
}

#[test]
fn a_slip_road_merge_parts_its_roadways_before_the_arms_end() {
    let n = sc::slip_merge();
    let l = lay(&n);
    assert_eq!(l.junctions.len(), 1);
    let j = &l.junctions[0];
    assert_eq!(j.kind, JunctionKind::Merge);
    assert_eq!(j.control, Control::Priority);
    let ramp = j.arms.iter().find(|a| a.street == 2).unwrap();
    let main = j.arms.iter().find(|a| a.street == 1).unwrap();
    // (the ramp's roadway clear of the main road's by half a metre at its end)
    let end = ramp.end_frame(j.centre);
    let off = (end.at - j.centre).dot(geom::right(main.heading)) - main.shift;
    let need = main.section.kerb_offset(1) + ramp.section.kerb_offset(0) + 0.5;
    assert!(off >= need - 1e-6, "{off} < {need}");
    assert!(j.arms.iter().all(|a| !a.stop_line && !a.crosswalk));
    assert!(geom::turn(main.heading, ramp.heading).abs() >= junction::MIN_GAP);
}

#[test]
fn ends_join_at_a_node_of_two_and_stop_at_a_dead_end() {
    let n = sc::dead_end_and_bend();
    let l = lay(&n);
    assert_eq!(l.junctions.len(), 1);
    assert_eq!(l.ends[2][1], EndAt::Joined { street: 3, at_end: false });
    assert_eq!(l.ends[3][0], EndAt::Joined { street: 2, at_end: true });
    assert_eq!(l.ends[3][1], EndAt::DeadEnd);
}

#[test]
fn the_plan_mirror_gives_the_apps_square_crossing() {
    // (cjunction's own test: four arms of the default profile, 6 m corners, crossings and
    // stop lines: each reaches 3.5 + 6 past the corner, the crossing and the stop line)
    use junction::cj::{self, CArm, Lane, Way};
    let arm = |h: f64| CArm {
        heading: h,
        shift: 0.0,
        left: -3.5,
        right: 3.5,
        walk: (3.0, 3.0),
        mouth: vec![Lane { x: -1.75, width: 3.15, way: Way::In }, Lane { x: 1.75, width: 3.15, way: Way::Out }],
        gate: Vec::new(),
        hold: None,
        taper: None,
        corner: 6.0,
        slip: None,
        crosswalk: true,
        stop_line: true,
    };
    let p = cj::plan(&[arm(0.0), arm(90.0), arm(180.0), arm(270.0)], None);
    assert!(p.problems.is_empty());
    for a in &p.arms {
        assert!((a.need - (9.5 + 0.5 + 3.0 + 0.5 + 0.3 + 0.5)).abs() < 1e-6, "{}", a.need);
    }
    let p = cj::plan(&[arm(0.0), arm(10.0), arm(180.0)], None);
    assert!(!p.problems.is_empty());
}

#[test]
fn a_narrow_fork_parts_as_a_y() {
    let n = sc::fork();
    let l = lay(&n);
    let bad = guarantees(&n.net, &l);
    let c = l.junctions.iter().find(|j| (j.centre - sc::v(0.0, 0.0)).length() < 1.0).expect("the fork's junction");
    eprintln!("fork: {:?}; notes {:?}", c.arms.iter().map(|a| (a.street, a.heading.round(), a.shift, a.reach, a.need, a.corner)).collect::<Vec<_>>(), l.notes);
    assert!(bad.is_empty(), "{bad:#?}");
    assert!(junction::testing::plan_problems(c, false).is_empty());
    // (the branch moved over beside the road west, a small nose between: the plan needs
    // little of either, and the branch's arm is short; the plate needed some 43 m of both)
    let k = c.arms.iter().position(|a| a.street == 2).unwrap();
    let w = c.arms.iter().position(|a| a.street == 1).unwrap();
    assert!(c.arms[k].shift.abs() > 1.0 && c.arms[w].shift == 0.0, "the branch moves over, the main road keeps its line");
    assert_eq!((k + 1) % c.arms.len(), w);
    assert!(c.arms[k].corner <= 1.0 + 1e-9);
    assert!(c.arms[k].need < 30.0 && c.arms[w].need < 30.0 && c.arms[k].reach < 30.0);
    // every street laid between its ends
    assert!(l.ends[2].iter().all(|e| matches!(e, EndAt::Junction { .. })));
}
