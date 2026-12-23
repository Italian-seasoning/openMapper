use openmapper_roadnet::{fixture, design, Options, geom};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = geom::V2::new(a[2].parse().unwrap(), a[3].parse().unwrap());
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    for (i, j) in d.layout.junctions.iter().enumerate() { if (j.centre - p).length() < 40.0 { println!("J{i} {:?} {:?} ring {:?} arms {}", j.kind, j.centre, j.ring.as_ref().map(|r| (r.radius, r.width, r.flat)), j.arms.len()); for a in &j.arms { let s=&d.net.streets[a.street]; println!("   street {} {:?} h {:.0} reach {:.1} {:?}", a.street, s.kind, a.heading, a.reach, s.ways); } } }
    for r in &d.net.rings { if (r.centre - p).length() < 60.0 { println!("ring {:?} r {:.1} node {:?} ways {:?}", r.centre, r.radius, r.node, r.ways); } }
    for w in &input.ways { if w.pts.iter().any(|q| (*q - p).length() < 15.0) { println!("way {} {:?}", w.id, w.tags); } }
}
