use openmapper_roadnet::{fixture, design, Options};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    for id in a[2..].iter().map(|s| s.parse::<usize>().unwrap()) {
        let j = &d.layout.junctions[id];
        println!("J{id} {:?} {:?} centre {:?} nodes {:?} outline {} ring {:?}", j.kind, j.control, j.centre, j.nodes, j.outline.len(), j.ring.as_ref().map(|r| r.radius));
        for a in &j.arms { println!("  street {} end {} h {:.0} shift {:.1} reach {:.1} need {:.1} corner {:.1} kit {:?}", a.street, a.at_end, a.heading, a.shift, a.reach, a.need, a.corner, a.kit); }
    }
    for n in d.layout.notes.iter().take(30) { println!("note: {n}"); }
}
