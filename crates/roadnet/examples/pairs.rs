use openmapper_roadnet::{fixture, design, Options, geom};
use openmapper_roadnet::check::IssueKind;
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let input = fixture::load(&a[1], 450.0).unwrap();
    let d = design(&input, &Options::default());
    let idx: std::collections::HashMap<usize, usize> = d.streets.iter().enumerate().map(|(i, s)| (s.street, i)).collect();
    for i in d.issues.iter().filter(|i| i.kind == IssueKind::Overlap && i.detail.contains(" and ")) {
        let nums: Vec<usize> = i.detail.split(|c: char| !c.is_ascii_digit()).filter_map(|t| t.parse().ok()).collect();
        let (x, y) = (nums[0], nums[2]);
        let desc = |si: usize| { let s = &d.net.streets[si]; let ds = &d.streets[idx[&si]]; let osm = geom::length(&s.axis); let fit: f64 = ds.segs.iter().map(|g| g.length).sum();
            format!("{si}:{:?} ow={} div={:?} w={:.1} hw=({:.1},{:.1}) len osm {osm:.0} fit {fit:.0} ends {:?}", s.kind, s.oneway, s.divided, ds.section.roadway_width(), ds.section.half_width(0), ds.section.half_width(1), ds.ends) };
        // OSM axes distance
        let dmin = d.net.streets[x].axis.iter().map(|p| geom::project(&d.net.streets[y].axis, *p).1.abs()).fold(f64::MAX, f64::min);
        println!("({:.0},{:.0}) osm-axis min dist {dmin:.1}\n  {}\n  {}", i.at.x, i.at.y, desc(x), desc(y));
    }
}
