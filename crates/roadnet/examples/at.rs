use openmapper_roadnet::{fixture, design, Options, geom};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = geom::V2::new(a[2].parse().unwrap(), a[3].parse().unwrap());
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    for (i, st) in d.streets.iter().enumerate() {
        let pts = geom::chain_points(&st.segs, 1.0);
        let (along, off) = geom::project(&pts, p);
        let s = &d.net.streets[st.street];
        if off.abs() < st.section.half_width(if off < 0.0 {0} else {1}) + 2.0 && along > 0.0 && along < geom::chain_length(&st.segs) {
            println!("laid {i} street {} {:?} ow {} div {:?} lanes {}+{} median {:?} {:.1} off {off:.1} along {along:.0} lift {:?} ways {:?}", st.street, s.kind, s.oneway, s.divided, st.section.lanes_fwd, st.section.lanes_back, st.section.median, st.section.median_width, d.lifts.get(i).map(|l| l.len()), s.ways);
        }
    }
    for (i, j) in d.layout.junctions.iter().enumerate() { if geom::inside(&j.outline, p) { println!("in junction {i} {:?}", j.kind); } }
}
