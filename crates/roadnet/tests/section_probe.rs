//! Probe (ignored): prints the streets near a point of a fixture, with their lifts.
use openmapper_roadnet::{design, fixture, Options};

#[test]
#[ignore]
fn probe() {
    let name = std::env::var("PROBE_SITE").unwrap_or("milton".into());
    let at: Vec<f64> = std::env::var("PROBE_AT").unwrap_or("150,150,40".into()).split(',').map(|s| s.parse().unwrap()).collect();
    let input = fixture::load(&name, 450.0).unwrap();
    let d = design(&input, &Options::default());
    let c = glam::DVec2::new(at[0], at[1]);
    for (i, st) in d.streets.iter().enumerate() {
        let pts = openmapper_roadnet::geom::chain_points(&st.segs, 2.0);
        let near = pts.iter().map(|p| (*p - c).length()).fold(f64::MAX, f64::min);
        let lift = &d.lifts[i];
        if near > at[2] && !(std::env::var("PROBE_LIFTS").is_ok() && !lift.is_empty()) { continue; }
        let s = &d.net.streets[st.street];
        let len: f64 = st.segs.iter().map(|g| g.length).sum();
        let lmax = lift.iter().map(|l| l.1).fold(0.0, f64::max);
        eprintln!("#{i} st{} {:?} bridge={} layer={} len={len:.1} {:?}->{:?} ends={:?} style={} lanes={}x{} sw=[{:.1},{:.1}] lift_max={lmax:.2} lift={:?}",
            st.street, s.kind, s.bridge, s.layer, pts.first().unwrap(), pts.last().unwrap(), st.ends, st.section.style, st.section.lanes_fwd, st.section.lanes_back, st.section.sides[0].sidewalk, st.section.sides[1].sidewalk,
            lift.iter().map(|l| (l.0 as i32, (l.1*10.0).round()/10.0)).collect::<Vec<_>>());
    }
}

#[test]
#[ignore]
fn probe_overlaps() {
    let name = std::env::var("PROBE_SITE").unwrap_or("moscow".into());
    let input = fixture::load(&name, 450.0).unwrap();
    let d = design(&input, &Options::default());
    for i in d.issues.iter().filter(|i| i.kind == openmapper_roadnet::check::IssueKind::Overlap && i.detail.contains(" and ")) {
        eprintln!("{:?}", i);
    }
    for (k, s) in d.net.streets.iter().enumerate() {
        if std::env::var("PROBE_IDS").unwrap_or_default().split(",").any(|x| x == k.to_string()) { eprintln!("{k} {:?} {:?} {:?}", s.kind, s.tags.get("service"), d.sections[k]); }
    }
}
