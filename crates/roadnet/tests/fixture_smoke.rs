//! The OSM extracts load (skipped without them).
#[test]
fn extracts_load() {
    for name in openmapper_roadnet::fixture::names() {
        let i = openmapper_roadnet::fixture::load(&name, 450.0).unwrap();
        let roads = i.ways.iter().filter(|w| !w.tag("highway").is_empty()).count();
        eprintln!("{name}: {} ways ({roads} highways), {} points, {:?}", i.ways.len(), i.points.len(), i.region);
        assert!(roads > 50);
    }
}
