use openmapper_roadnet::{fixture, design, Options};
use openmapper_roadnet::check::IssueKind;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    for i in d.issues.iter().filter(|i| matches!(i.kind, IssueKind::Overlap | IssueKind::JunctionsOverlap | IssueKind::OffArm | IssueKind::PathOnRoad | IssueKind::Wobble)) {
        println!("{:?} ({:.0},{:.0}) {}", i.kind, i.at.x, i.at.y, i.detail);
    }
    let laid: std::collections::HashSet<usize> = d.streets.iter().map(|s| s.street).collect();
    let mut dropped = 0;
    for (si, s) in d.net.streets.iter().enumerate() {
        if s.ring.is_none() && !d.layout.absorbed.contains(&si) && !laid.contains(&si) { dropped += 1; println!("dropped street {si} {:?} link {} len {:.0}", s.kind, s.link, openmapper_roadnet::geom::length(&s.axis)); }
    }
    println!("dropped {dropped}");
    for n in d.notes.iter().filter(|n| n.starts_with("street")) { println!("note {n}"); }
}
