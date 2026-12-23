//! Roads: OpenStreetMap's ways handed to the road network designer (`openmapper_roadnet`,
//! `docs/roadnet.md`), which designs every street, junction, roundabout, path and roadside
//! thing before anything is laid. Here: the ways the options choose, in world metres; the
//! design back; what the roads take up, for the buildings and trees to keep off.

use std::collections::HashSet;

use glam::DVec2;
use openmapper_roadnet as rn;

use super::{Evidence, Options};

/// Lane width (m) a ring's lanes are counted with by the editor's own ring builder.
pub const LANE: f64 = 3.5;

/// How far outside a roundabout's ring the roads that ran onto it end (m) (the editor's
/// street model).
pub const RING_GAP: f64 = 2.0;

pub struct RoadPlan {
    pub design: rn::Design,
    /// Railways and tram tracks (world polylines, tram?).
    pub tracks: Vec<(Vec<DVec2>, bool)>,
    pub notes: Vec<String>,
}

impl RoadPlan {
    /// What the roads take up: (line, half width), for keeping buildings and trees off them —
    /// each laid street with its sidewalks, each path, each track.
    pub fn corridors(&self) -> Vec<(Vec<DVec2>, f64)> {
        let d = &self.design;
        // (a tunnel's street lies under whatever stands above it)
        let streets = d.streets.iter().filter(|s| !d.net.streets[s.street].tunnel).map(|s| (rn::geom::chain_points(&s.segs, 2.0), s.section.half_width(0).max(s.section.half_width(1))));
        let paths = d.paths.iter().map(|p| (p.pts.clone(), p.width * 0.5 + 0.3));
        let tracks = self.tracks.iter().map(|t| (t.0.clone(), 3.0));
        streets.chain(paths).chain(tracks).collect()
    }

    /// The paved areas no street's band covers: the junctions' outlines.
    pub fn plates(&self) -> Vec<Vec<DVec2>> {
        self.design.layout.junctions.iter().map(|j| j.outline.clone()).filter(|o| o.len() >= 3).collect()
    }

    /// Everything the design paves.
    pub fn keepout(&self) -> rn::props::Keepout {
        rn::props::Keepout::of_design(&self.design)
    }

    /// (streets laid, of them divided)
    pub fn counts(&self) -> (usize, usize) {
        let d = &self.design;
        (d.streets.len(), d.streets.iter().filter(|s| d.net.streets[s.street].divided.is_some()).count())
    }

    /// Zebra crossings: the junctions' arms with one and those along the streets.
    pub fn crossings(&self) -> usize {
        self.design.zebras.len() + self.design.layout.junctions.iter().map(|j| j.arms.iter().filter(|a| a.crosswalk).count()).sum::<usize>()
    }

    /// Whether a point lies by a laid street (within `reach` of its axis).
    pub fn near_street(&self, p: DVec2, reach: f64) -> bool {
        self.design.streets.iter().any(|s| {
            let pts = rn::geom::chain_points(&s.segs, 4.0);
            rn::geom::dist_to_line(&pts, p) < reach
        })
    }
}

/// Is a road of this kind among those ticked?
pub fn kind_wanted(highway: &str, opt: &Options) -> bool {
    match highway.trim_end_matches("_link") {
        "motorway" | "trunk" | "primary" | "secondary" => opt.main_roads,
        "tertiary" | "unclassified" => opt.minor_roads,
        "residential" | "living_street" => opt.residential,
        "service" | "track" => opt.service_roads,
        _ => true,
    }
}

/// The ways the chosen bus lines run along (every line's when none is chosen).
pub fn bus_ways(osm: &super::osm::OsmData, lines: &[String]) -> HashSet<i64> {
    osm.routes.iter().filter(|r| lines.is_empty() || lines.iter().any(|l| l.eq_ignore_ascii_case(&r.number))).flat_map(|r| r.ways.iter().copied()).collect()
}

fn is_road(highway: &str) -> bool {
    matches!(highway.trim_end_matches("_link"), "motorway" | "trunk" | "primary" | "secondary" | "tertiary" | "unclassified" | "residential" | "living_street" | "service" | "track" | "busway" | "road")
}

/// The designer's input: every `highway` way the options keep (paths always, the roads of
/// the kinds ticked or of the bus lines chosen — a roundabout whole when any of it is kept),
/// in world metres; the tagged points; the region by the map's place on the Earth.
pub fn input(ev: &Evidence, opt: &Options) -> rn::Input {
    let on_lines = opt.bus_routes.then(|| bus_ways(&ev.osm, &opt.bus_lines));
    let keep_road = |w: &super::osm::Way| match &on_lines {
        Some(on) => on.contains(&w.id),
        None => kind_wanted(w.tag("highway"), opt),
    };
    let ring = |w: &super::osm::Way| matches!(w.tag("junction"), "roundabout" | "circular");
    // (a roundabout is kept whole when a kept road touches it or any piece of it is kept)
    let kept_nodes: HashSet<i64> = ev.osm.ways.iter().filter(|w| is_road(w.tag("highway")) && !ring(w) && keep_road(w)).flat_map(|w| w.nodes.iter().copied()).collect();
    let mut ring_ok: HashSet<i64> = HashSet::new();
    let pieces: Vec<&super::osm::Way> = ev.osm.ways.iter().filter(|w| is_road(w.tag("highway")) && ring(w)).collect();
    let mut grow = true;
    let mut ring_nodes: HashSet<i64> = HashSet::new();
    while grow {
        grow = false;
        for w in &pieces {
            if ring_ok.contains(&w.id) {
                continue;
            }
            if keep_road(w) || w.nodes.iter().any(|n| kept_nodes.contains(n) || ring_nodes.contains(n)) {
                ring_ok.insert(w.id);
                ring_nodes.extend(w.nodes.iter().copied());
                grow = true;
            }
        }
    }
    let ways = ev
        .osm
        .ways
        .iter()
        .filter(|w| !w.tag("highway").is_empty())
        .filter(|w| !is_road(w.tag("highway")) || if ring(w) { ring_ok.contains(&w.id) } else { keep_road(w) })
        .filter(|w| w.nodes.len() == w.pts.len() && w.pts.len() >= 2)
        .map(|w| rn::Way { id: w.id, nodes: w.nodes.clone(), pts: w.pts.iter().map(|p| ev.world(*p)).collect(), tags: w.tags.iter().map(|(k, v)| (k.clone(), v.clone())).collect() })
        .collect();
    let points = ev
        .osm
        .points
        .iter()
        .map(|p| rn::Point { id: p.id, at: ev.world(p.at), tags: p.tags.iter().map(|(k, v)| (k.clone(), v.clone())).collect() })
        .filter(|p| ev.inside(p.at))
        .collect();
    let middle = (ev.clip.0 + ev.clip.1) * 0.5;
    let (lat, lon) = ev.georef.lat_lon(middle);
    rn::Input {
        ways,
        points,
        clip: rn::geom::Bbox { min: ev.clip.0, max: ev.clip.1 },
        left_hand: opt.left_hand,
        region: rn::Region::at(lat, lon),
        seed: opt.seed,
    }
}

/// The plan of the roads.
pub fn plan(ev: &Evidence, opt: &Options) -> RoadPlan {
    let mut notes = Vec::new();
    if opt.bus_routes {
        if ev.osm.routes.is_empty() {
            notes.push(crate::i18n::tr("No bus lines in the data (an older download, or none mapped here): download OSM again", "В данных нет автобусных маршрутов (старая загрузка или их тут не нанесли): скачайте OSM заново").to_string());
        }
        let lines = if opt.bus_lines.is_empty() { crate::i18n::tr("all", "все").to_string() } else { opt.bus_lines.join(", ") };
        notes.push(format!("{} {lines}", crate::i18n::tr("Only the roads of the bus lines:", "Только дороги автобусных линий:")));
    }
    let input = input(ev, opt);
    let design = rn::design(&input, &rn::Options { paths: opt.paths, props: opt.lamps || opt.furniture || opt.street_trees });
    let tracks = if !opt.tracks {
        Vec::new()
    } else {
        ev.osm
            .ways
            .iter()
            .filter(|w| matches!(w.tag("railway"), "rail" | "tram" | "light_rail" | "narrow_gauge") && matches!(w.tag("tunnel"), "" | "no"))
            .map(|w| (w.pts.iter().map(|p| ev.world(*p)).collect::<Vec<_>>(), w.tag("railway") == "tram"))
            .filter(|t| t.0.iter().any(|p| ev.inside(*p)))
            .collect()
    };
    let d = &design;
    let divided = d.streets.iter().filter(|s| d.net.streets[s.street].divided.is_some()).count();
    let rings = d.layout.junctions.iter().filter(|j| j.ring.is_some()).count();
    notes.insert(
        0,
        format!(
            "{} {} {}, {divided} {}, {} {}, {} {rings}",
            crate::i18n::tr("Roads:", "Дороги:"),
            d.streets.len(),
            crate::i18n::tr("streets", "улиц"),
            crate::i18n::tr("divided", "с разделителем"),
            d.layout.junctions.len(),
            crate::i18n::tr("junctions", "перекрёстков"),
            crate::i18n::tr("roundabouts", "кольцевых"),
        ),
    );
    if !d.issues.is_empty() {
        let mut kinds: Vec<String> = d.issues.iter().map(|i| format!("{:?}", i.kind)).collect();
        kinds.sort();
        kinds.dedup();
        notes.push(format!("{} {} ({})", crate::i18n::tr("Design check:", "Проверка проекта:"), d.issues.len(), kinds.join(", ")));
    }
    notes.extend(d.notes.iter().take(20).cloned());
    RoadPlan { design, tracks, notes }
}
