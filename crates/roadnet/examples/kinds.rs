use openmapper_roadnet::{fixture, design, Options, geom};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    for (i, st) in d.streets.iter().enumerate() {
        let s = &d.net.streets[st.street];
        if format!("{:?}", s.kind).contains(&a[2]) {
            let p0 = st.segs[0].start; let p1 = st.segs.last().unwrap().end();
            println!("laid {i} street {} {:?} ow {} lanes {}+{} med {:?} {:.1} lw {:.2} ({:.0},{:.0})->({:.0},{:.0}) bridge {} layer {} lifted {} ways {:?}", st.street, s.kind, s.oneway, st.section.lanes_fwd, st.section.lanes_back, st.section.median, st.section.median_width, st.section.lane_width, p0.x,p0.y,p1.x,p1.y, s.bridge, s.layer, !d.lifts[i].is_empty(), s.ways);
        }
    }
}
