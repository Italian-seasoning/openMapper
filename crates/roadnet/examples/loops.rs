use openmapper_roadnet::{fixture, geom, design, Options};
use openmapper_roadnet::junction::EndAt;
fn main() {
    let name = std::env::args().nth(1).unwrap_or("spandau".into());
    let input = fixture::load(&name, 450.0).unwrap();
    let d = design(&input, &Options::default());
    let mut n = 0;
    for ds in &d.streets {
        let s = &d.net.streets[ds.street];
        let osm = geom::length(&s.axis);
        let fit: f64 = ds.segs.iter().map(|g| g.length).sum();
        let sweep: f64 = ds.segs.iter().map(|g| g.sweep().abs()).sum();
        if fit > osm * 1.3 + 5.0 || sweep > 200.0 {
            n += 1;
            let p0 = ds.segs[0].start; let p1 = ds.segs.last().unwrap().end();
            let (a0, d0) = geom::project(&s.axis, p0); let (a1, d1) = geom::project(&s.axis, p1);
            let e = |k: usize| match d.layout.ends[ds.street][k] { EndAt::Junction{junction, arm} => { let j=&d.layout.junctions[junction]; let a=&j.arms[arm]; format!("J{junction}/{arm} {:?} reach {:.0} shift {:.1} h {:.0} at_end {}", j.kind, a.reach, a.shift, a.heading, a.at_end) }, x => format!("{x:?}") };
            println!("street {} {:?} osm {osm:.0} fit {fit:.0} sweep {sweep:.0} | start along {a0:.1} off {d0:.1} | end along {a1:.1} off {d1:.1}\n   from: {}\n   to:   {}", ds.street, s.kind, e(0), e(1));
        }
    }
    println!("{n} loops of {}", d.streets.len());
}
