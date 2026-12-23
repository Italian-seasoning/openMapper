use openmapper_roadnet::{fixture, design, Options};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    for id in a[2..].iter() {
        if let Some(w) = id.strip_prefix('w') { let w: i64 = w.parse().unwrap();
            for p in d.paths.iter().filter(|p| p.way == w) { println!("path w{w} {:?} width {} layer {} bridge {} tunnel {} pts {}", p.kind, p.width, p.layer, p.bridge, p.tunnel, p.pts.len()); }
            for x in input.ways.iter().filter(|x| x.id == w) { println!("  osm {:?}", x.tags); }
            continue; }
        let si: usize = id.parse().unwrap(); let s = &d.net.streets[si];
        println!("street {si} {:?} layer {} bridge {} tunnel {} ways {:?} sidewalk {:?}", s.kind, s.layer, s.bridge, s.tunnel, s.ways, s.sidewalk);
    }
}
