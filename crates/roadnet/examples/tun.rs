use openmapper_roadnet::{fixture, design, Options};
use openmapper_roadnet::junction::EndAt;
fn main() {
    for n in ["evry","mkad","spandau","milton","moscow"] {
        let input = fixture::load(n, 450.0).unwrap();
        let d = design(&input, &Options::default());
        let t: Vec<_> = d.streets.iter().filter(|s| d.net.streets[s.street].tunnel).collect();
        let js = t.iter().flat_map(|s| s.ends.iter()).filter(|e| matches!(e, EndAt::Junction{..})).count();
        println!("{n}: {} tunnel streets, {} tunnel ends at junctions", t.len(), js);
    }
}
