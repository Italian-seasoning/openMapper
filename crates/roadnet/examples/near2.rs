use openmapper_roadnet::{fixture, design, Options, geom};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let p = geom::V2::new(a[2].parse().unwrap(), a[3].parse().unwrap());
    let r: f64 = a[4].parse().unwrap();
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    for (i, st) in d.streets.iter().enumerate() {
        let pts = geom::chain_points(&st.segs, 2.0);
        if pts.iter().any(|q| (*q - p).length() < r) {
            let s = &d.net.streets[st.street];
            println!("laid {i} street {} {:?} len {:.0} ends {:?} lift {}", st.street, s.kind, geom::chain_length(&st.segs), st.ends, d.lifts.get(i).map_or(0, |l| l.len()));
        }
    }
}
