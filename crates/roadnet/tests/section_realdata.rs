//! Stage C over the real extracts (skipped without them): the rules every section keeps, the
//! styles and widths per kind (printed), and streets running side by side not overlapping.

use std::collections::BTreeMap;

use openmapper_roadnet::check::{self, IssueKind};
use openmapper_roadnet::section::{self, OUTSIDE_CAP};
use openmapper_roadnet::streets::Sidewalk;
use openmapper_roadnet::topo::Kind;
use openmapper_roadnet::{design, fixture, streets, topo, Options};

#[test]
fn sections_of_the_extracts() {
    for name in fixture::names() {
        let Some(input) = fixture::load(&name, 450.0) else { continue };
        let g = topo::build(&input);
        let net = streets::build(&g, &input);
        let (secs, notes) = section::sections_noted(&net, &input);
        assert_eq!(secs.len(), net.streets.len());
        // Deterministic.
        assert_eq!(secs, section::sections(&net, &input));
        type Row = (usize, f64, f64, f64, BTreeMap<String, usize>);
        let mut by_kind: BTreeMap<String, Row> = BTreeMap::new();
        for (s, sec) in net.streets.iter().zip(&secs) {
            assert!(sec.total_width().is_finite() && sec.total_width() > 0.0);
            assert!(sec.lane_width + 1e-9 >= check::min_lane(s.kind) || s.ring.is_some(), "{name}: {s:?} {sec:?}");
            for i in 0..2 {
                let tagged = matches!(s.sidewalk[i], Sidewalk::Yes(_));
                let side = &sec.sides[i];
                // No sidewalks or verges on motorways, trunk roads and slip roads unless mapped.
                if (s.link || matches!(s.kind, Kind::Motorway | Kind::Trunk)) && !tagged && s.ring.is_none() {
                    assert_eq!(side.sidewalk, 0.0, "{name}: {:?} link={} has a sidewalk", s.kind, s.link);
                    assert_eq!(side.verge, 0.0, "{name}: {:?} link={} has a verge", s.kind, s.link);
                }
                // At most ~6 m outside a kerb (more only for a wider mapped sidewalk).
                assert!(side.outside() <= OUTSIDE_CAP.max(side.sidewalk) + 1e-9, "{name}: {sec:?}");
            }
            // Untagged one-way minor roads: one lane.
            if s.oneway && s.divided.is_none() && s.lanes.is_none() && s.width.is_none() && s.ring.is_none()
                && matches!(s.kind, Kind::Residential | Kind::Service | Kind::LivingStreet | Kind::Busway | Kind::Unclassified)
            {
                assert_eq!((sec.lanes_fwd, sec.lanes_back), (1, 0), "{name}: {s:?}");
                assert!(sec.roadway_width() <= 6.5, "{name}: one-way {:?} {:.1} m", s.kind, sec.roadway_width());
            }
            if s.kind == Kind::Busway && s.oneway && s.lanes.is_none() && s.width.is_none() {
                assert!(sec.roadway_width() <= 4.6, "{name}: one-way busway {:.1} m", sec.roadway_width());
            }
            let k = format!("{:?}{}{}{}", s.kind, if s.link { " link" } else { "" }, if s.oneway { " oneway" } else { "" }, if s.ring.is_some() { " ring" } else if s.divided.is_some() { " divided" } else { "" });
            let e = by_kind.entry(k).or_insert((0, f64::MAX, 0.0, 0.0, BTreeMap::new()));
            let w = sec.roadway_width();
            e.0 += 1;
            e.1 = e.1.min(w);
            e.2 = e.2.max(w);
            e.3 += w;
            *e.4.entry(sec.style.clone()).or_default() += 1;
        }
        eprintln!("── {name} ({:?}): {} streets", input.region, net.streets.len());
        for (k, (n, lo, hi, sum, styles)) in by_kind {
            eprintln!("  {k:<30} {n:>4}  kerb-to-kerb {lo:.1}–{hi:.1} (mean {:.1})  {styles:?}", sum / n as f64);
        }
        for n in &notes {
            eprintln!("  {n}");
        }
    }
}

/// Street–street roadway overlaps of a designed extract (what `examples/pairs` lists).
fn street_overlaps(name: &str) -> Option<usize> {
    let input = fixture::load(name, 450.0)?;
    let d = design(&input, &Options::default());
    Some(d.issues.iter().filter(|i| i.kind == IssueKind::Overlap && i.detail.contains(" and ")).count())
}

/// Streets running side by side are squeezed apart (before the squeeze: evry 12, mkad 12,
/// spandau 0, moscow 2, milton 4; mkad 11 since its yard drives got sidewalks both sides: two one-way drives 219/220 OSM draws 4 m apart, their sections unchanged, their fitted axes moved by the wider junctions round them). What is left is OSM drawing two ways as one corridor (axes
/// 0–3 m apart, or a road inside a divided road's median) or the fitted axes leaving OSM's.
#[test]
fn side_by_side_streets_do_not_overlap() {
    for (name, most) in [("spandau", 0), ("moscow", 2), ("evry", 4), ("mkad", 11), ("milton", 4)] {
        let Some(n) = street_overlaps(name) else { continue };
        eprintln!("{name}: {n} street-street overlaps");
        assert!(n <= most, "{name}: {n} street-street overlaps (at most {most})");
    }
}
