//! Roads read from OpenStreetMap as a road designer reads them: the ways into a street model
//! (`crate::street_model`: chains, divided roads from carriageways running side by side,
//! sidewalks taken into their street, slip roads as merges), each street's cross-section from
//! its tags (`lanes`, `lanes:forward/backward`, `width`), a LiDAR measure of its carriageway
//! where there is no tag, and the class's usual lanes where there is neither.

use std::collections::{HashMap, HashSet};

use glam::DVec2;

use super::{Evidence, Options};
use crate::street_model::{self, Network, RawWay};

/// Lane width (m) the cross-sections are made with.
pub const LANE: f64 = 3.4;

/// How far outside a roundabout's ring the roads that ran onto it are cut back to (m).
pub const RING_GAP: f64 = 2.0;

/// Where a street's width came from (shown in the window).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Tags,
    Lidar,
    Usual,
}

pub struct RoadPlan {
    /// Original locations of the controls belonging to a relocated junction.
    pub origins: Vec<(usize, DVec2)>,
    pub net: Network,
    /// Streets whose source ways explicitly exclude lane markings.
    pub unmarked: HashSet<usize>,
    /// Per street: lanes forward and back (a divided street's two carriageways), and where
    /// they came from.
    pub lanes: Vec<(u8, u8, Source)>,
    /// Railways and tram tracks (world polylines, their kind).
    pub tracks: Vec<(Vec<DVec2>, bool)>,
    pub notes: Vec<String>,
}

impl RoadPlan {
    /// What the roads take up: (axis, half width with sidewalks), for keeping buildings and
    /// trees off them.
    pub fn corridors(&self) -> Vec<(Vec<DVec2>, f64)> {
        let rings = self.net.rings.iter().map(|r| {
            let r0 = r.radius.max(crate::roundabout::MIN_RADIUS);
            let circle: Vec<DVec2> = (0..=48).map(|k| r.centre + DVec2::from_angle(k as f64 / 48.0 * std::f64::consts::TAU) * r0).collect();
            (circle, r.lanes as f64 * LANE * 0.5 + 3.0)
        });
        self.net.streets.iter().enumerate().map(|(i, s)| (s.axis.clone(), self.net.corridor(i))).chain(rings).chain(self.tracks.iter().map(|t| (t.0.clone(), 3.0))).collect()
    }
}

/// The ways OSM has as the street model takes them (world metres; a way drawn against its
/// one-way direction, `oneway=-1`, turned round).
/// The ways read, the roads `keep` does not choose left out; and the nodes those met the rest at.
pub fn raw_ways(ev: &Evidence, keep: &dyn Fn(&RawWay) -> bool) -> (Vec<RawWay>, HashSet<i64>) {
    let mut out = Vec::new();
    // (the ways a bus line runs along: a pedestrian street or a bus road there is a road)
    let bus = bus_ways(&ev.osm, &[]);
    for w in ev.osm.ways.iter().filter(|w| !w.tag("highway").is_empty() && !skipped(w)) {
        let mut pts: Vec<DVec2> = w.pts.iter().map(|p| ev.world(*p)).collect();
        let mut nodes = w.nodes.clone();
        if nodes.len() != pts.len() || pts.len() < 2 {
            continue;
        }
        // (only what reaches into the area: a way far outside is left to its own map)
        if !pts.iter().any(|p| ev.inside(*p)) {
            continue;
        }
        let mut tags = w.tags.clone();
        let psv = |k: &str| matches!(w.tag(k), "yes" | "designated");
        let buses = bus.contains(&w.id) || psv("bus") || psv("psv") || psv("trolleybus");
        if w.tag("highway") == "busway" || (matches!(w.tag("highway"), "pedestrian" | "footway" | "service") && buses) {
            // (a bus road, a bridge or a lane only buses use, is a road like any other)
            let as_road = if w.tag("highway") == "pedestrian" || w.tag("highway") == "footway" { "living_street" } else { "unclassified" };
            tags.insert("highway".into(), as_road.into());
        }
        if w.tag("oneway") == "-1" {
            pts.reverse();
            nodes.reverse();
            tags.insert("oneway".into(), "yes".into());
            // (its lanes forward and back change places)
            let (f, b) = (tags.remove("lanes:forward"), tags.remove("lanes:backward"));
            if let Some(b) = b {
                tags.insert("lanes:forward".into(), b);
            }
            if let Some(f) = f {
                tags.insert("lanes:backward".into(), f);
            }
        }
        out.push(RawWay { id: w.id, tags, nodes, pts });
    }
    // the roads chosen (paths are not asked here)
    let dropped = not_chosen(&out, keep);
    let mut cut: HashSet<i64> = out.iter().filter(|w| dropped.contains(&w.id)).flat_map(|w| w.nodes.iter().copied()).collect();
    out.retain(|w| !dropped.contains(&w.id));
    // a road's stub off a junction (a few metres of street ending there, a square's way in
    // drawn to its edge): laid, an arm of the junction's plate going nowhere
    let mut stubs = stubs(&out);
    stubs.extend(median_crossings(&out));
    cut.extend(out.iter().filter(|w| stubs.contains(&w.id)).flat_map(|w| w.nodes.iter().copied()));
    out.retain(|w| !stubs.contains(&w.id));
    // service ways lying along a street (a car park's way in beside the kerb, a lay-by): laid,
    // they would be a slab of asphalt over its sidewalk
    let along = alongside(&out);
    out.retain(|w| !along.contains(&w.id));
    // service ways touching no other road (a car park's aisle mapped on its own, a yard): they
    // would stand on the map as loose strips of asphalt
    let mut uses: HashMap<i64, u32> = HashMap::new();
    for w in &out {
        for n in &w.nodes {
            *uses.entry(*n).or_default() += 1;
        }
    }
    out.retain(|w| {
        let service = matches!(w.tag("highway"), "service" | "track");
        !service || w.nodes.iter().any(|n| uses.get(n).copied().unwrap_or(0) > 1)
    });
    (out, cut)
}

/// Roads shorter than 15 m with one end free (no other road there) and the other at a junction
/// (two roads or more go on from it): stubs.
fn stubs(ways: &[RawWay]) -> HashSet<i64> {
    let road = |w: &RawWay| is_road(w.tag("highway")) && !matches!(w.tag("junction"), "roundabout" | "circular");
    // (a node's degree among the roads: an end of a way counts once, a way going through twice)
    let mut deg: HashMap<i64, u32> = HashMap::new();
    for w in ways.iter().filter(|w| is_road(w.tag("highway"))) {
        let n = w.nodes.len();
        for (i, id) in w.nodes.iter().enumerate() {
            *deg.entry(*id).or_default() += if i == 0 || i + 1 == n { 1 } else { 2 };
        }
    }
    let d = |id: &i64| deg.get(id).copied().unwrap_or(0);
    ways.iter()
        .filter(|w| road(w) && w.nodes.len() >= 2 && w.pts.windows(2).map(|p| (p[1] - p[0]).length()).sum::<f64>() < 15.0)
        .filter(|w| {
            let (a, b) = (&w.nodes[0], w.nodes.last().unwrap());
            (d(a) == 1 && d(b) >= 3) || (d(b) == 1 && d(a) >= 3)
        })
        .map(|w| w.id)
        .collect()
}

/// Short ways across a divided street's median (a turn from one carriageway into the other,
/// under 35 m): both ends on one-way ways of one name, the way itself of that name or none.
/// Laid, a road of its own with stop lines in the middle of the junction; in OMSI the median just
/// has a gap there.
fn median_crossings(ways: &[RawWay]) -> HashSet<i64> {
    let mut names_at: HashMap<i64, Vec<(i64, &str)>> = HashMap::new();
    for w in ways.iter().filter(|w| is_road(w.tag("highway")) && street_model::is_oneway(w) && !w.tag("name").is_empty()) {
        for n in &w.nodes {
            names_at.entry(*n).or_default().push((w.id, w.tag("name")));
        }
    }
    ways.iter()
        .filter(|w| is_road(w.tag("highway")) && w.nodes.len() >= 2 && w.pts.windows(2).map(|p| (p[1] - p[0]).length()).sum::<f64>() < 35.0)
        .filter(|w| {
            let at = |n: &i64| names_at.get(n).map(|v| v.iter().filter(|x| x.0 != w.id).copied().collect::<Vec<_>>()).unwrap_or_default();
            let (a, b) = (at(&w.nodes[0]), at(w.nodes.last().unwrap()));
            a.iter().any(|x| b.iter().any(|y| x.1 == y.1 && x.0 != y.0 && (w.tag("name").is_empty() || w.tag("name") == x.1)))
                // (not a piece of one carriageway between them)
                && !street_model::is_oneway(w)
        })
        .map(|w| w.id)
        .collect()
}

/// Is a way a road (a carriageway) rather than a path?
fn is_road(highway: &str) -> bool {
    matches!(highway.trim_end_matches("_link"), "motorway" | "trunk" | "primary" | "secondary" | "tertiary" | "unclassified" | "residential" | "living_street" | "service" | "track")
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

/// The roads not chosen (`keep` says of each road; paths are always kept). A roundabout goes
/// whole or not at all: kept when any piece of it is chosen or a chosen road runs onto it (its
/// pieces are often of another kind than the roads meeting there, and a line drives only part
/// of it).
fn not_chosen(ways: &[RawWay], keep: &dyn Fn(&RawWay) -> bool) -> HashSet<i64> {
    let ring = |w: &RawWay| matches!(w.tag("junction"), "roundabout" | "circular");
    let road = |w: &RawWay| is_road(w.tag("highway"));
    // the nodes of the chosen roads
    let held: HashSet<i64> = ways.iter().filter(|w| road(w) && !ring(w) && keep(w)).flat_map(|w| w.nodes.iter().copied()).collect();
    // the roundabouts, their pieces joined by the nodes they share
    let pieces: Vec<&RawWay> = ways.iter().filter(|w| road(w) && ring(w)).collect();
    let mut group: Vec<usize> = (0..pieces.len()).collect();
    fn root(g: &mut [usize], mut i: usize) -> usize {
        while g[i] != i {
            g[i] = g[g[i]];
            i = g[i];
        }
        i
    }
    let mut first_of: HashMap<i64, usize> = HashMap::new();
    for (i, w) in pieces.iter().enumerate() {
        for n in &w.nodes {
            match first_of.get(n) {
                Some(&j) => {
                    let (a, b) = (root(&mut group, i), root(&mut group, j));
                    group[a] = b;
                }
                None => {
                    first_of.insert(*n, i);
                }
            }
        }
    }
    let mut kept_groups: HashSet<usize> = HashSet::new();
    for (i, w) in pieces.iter().enumerate() {
        if keep(w) || w.nodes.iter().any(|n| held.contains(n)) {
            kept_groups.insert(root(&mut group, i));
        }
    }
    let mut out = HashSet::new();
    for (i, w) in pieces.iter().enumerate() {
        if !kept_groups.contains(&root(&mut group, i)) {
            out.insert(w.id);
        }
    }
    out.extend(ways.iter().filter(|w| road(w) && !ring(w) && !keep(w)).map(|w| w.id));
    out
}

/// Ways of the highway key that are not roads to build: a car park's aisles, driveways, ways
/// planned or being built, areas, platforms and corridors.
fn skipped(w: &super::osm::Way) -> bool {
    matches!(w.tag("highway"), "construction" | "proposed" | "planned" | "abandoned" | "razed" | "platform" | "corridor" | "elevator" | "raceway" | "bus_stop" | "services" | "rest_area")
        || matches!(w.tag("service"), "parking_aisle" | "driveway" | "drive-through" | "emergency_access")
        || w.tag("area") == "yes"
}

fn num(s: &str) -> Option<f64> {
    s.trim().trim_end_matches('m').trim().replace(',', ".").parse::<f64>().ok().filter(|v| *v > 0.0)
}

/// The lanes a way's tags give: (forward, back), None where they say nothing.
pub fn tagged_lanes(tags: &HashMap<String, String>, oneway: bool) -> Option<(u8, u8)> {
    let t = |k: &str| tags.get(k).and_then(|v| num(v)).map(|v| v.round() as u8);
    let (f, b, all) = (t("lanes:forward"), t("lanes:backward"), t("lanes"));
    if oneway {
        return all.or(f).map(|n| (n.max(1), 0));
    }
    match (f, b, all) {
        (Some(f), Some(b), _) => Some((f.max(1), b.max(1))),
        (Some(f), None, Some(a)) => Some((f.max(1), a.saturating_sub(f).max(1))),
        (None, Some(b), Some(a)) => Some((a.saturating_sub(b).max(1), b.max(1))),
        (None, None, Some(a)) => Some((a.div_ceil(2).max(1), (a / 2).max(1))),
        _ => None,
    }
}

/// The service ways (and tracks) that lie along a street: seven tenths of them, sampled every
/// 2 m, closer to its axis than its carriageway and theirs side by side would be (6.5 m, a main
/// road 9 m).
pub fn alongside(ways: &[RawWay]) -> std::collections::HashSet<i64> {
    let service = |w: &RawWay| matches!(w.tag("highway"), "service" | "track");
    let reach = |w: &RawWay| -> Option<f64> {
        match w.tag("highway").trim_end_matches("_link") {
            "motorway" | "trunk" | "primary" | "secondary" => Some(9.0),
            "tertiary" | "unclassified" | "residential" | "living_street" => Some(6.5),
            _ => None,
        }
    };
    let bbox = |p: &[DVec2]| p.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), q| (a.min(*q), b.max(*q)));
    let roads: Vec<(&RawWay, f64, (DVec2, DVec2))> = ways.iter().filter_map(|w| reach(w).map(|r| (w, r, bbox(&w.pts)))).collect();
    let mut out = std::collections::HashSet::new();
    for w in ways.iter().filter(|w| service(w)) {
        let (lo, hi) = bbox(&w.pts);
        let near: Vec<&(&RawWay, f64, (DVec2, DVec2))> = roads.iter().filter(|(_, r, (a, b))| a.x - r <= hi.x && b.x + r >= lo.x && a.y - r <= hi.y && b.y + r >= lo.y).collect();
        if near.is_empty() {
            continue;
        }
        let (mut close, mut all) = (0usize, 0usize);
        for seg in w.pts.windows(2) {
            let len = (seg[1] - seg[0]).length();
            let n = (len / 2.0).ceil().max(1.0) as usize;
            for k in 0..n {
                let p = seg[0].lerp(seg[1], (k as f64 + 0.5) / n as f64);
                all += 1;
                let hit = near.iter().any(|(r, reach, _)| r.pts.windows(2).any(|q| crate::roads::dist_to_segment(p, q[0], q[1]) < *reach));
                close += usize::from(hit);
            }
        }
        if all > 0 && close * 10 >= all * 7 {
            out.insert(w.id);
        }
    }
    out
}

/// The lanes a road of this kind usually has each way where nothing says (a divided road's
/// carriageway, or each way of an undivided one).
pub fn usual_lanes(highway: &str, divided: bool, oneway: bool) -> u8 {
    let h = highway.trim_end_matches("_link");
    let link = highway.ends_with("_link");
    if link {
        return 1;
    }
    match (h, divided || oneway) {
        ("motorway", _) => 2,
        ("trunk", true) => 2,
        ("primary", true) => 2,
        ("secondary", true) => 2,
        _ => 1,
    }
}

/// The most lanes each way a street of this kind is given from its tagged width alone: the
/// usual lanes, one more on a main road.
pub fn width_lanes_cap(highway: &str, oneway: bool) -> u8 {
    let main = matches!(highway.trim_end_matches("_link"), "motorway" | "trunk" | "primary" | "secondary");
    usual_lanes(highway, false, oneway) + u8::from(main)
}

/// The plan of the roads.
pub fn plan(ev: &Evidence, opt: &Options) -> RoadPlan {
    let mut notes = Vec::new();
    let (all, cut) = if opt.bus_routes {
        let on = bus_ways(&ev.osm, &opt.bus_lines);
        if ev.osm.routes.is_empty() {
            notes.push(crate::i18n::tr("No bus lines in the data (an older download, or none mapped here): download OSM again", "В данных нет автобусных маршрутов (старая загрузка или их тут не нанесли): скачайте OSM заново").to_string());
        }
        let lines = if opt.bus_lines.is_empty() { crate::i18n::tr("all", "все").to_string() } else { opt.bus_lines.join(", ") };
        notes.push(format!("{} {lines}", crate::i18n::tr("Only the roads of the bus lines:", "Только дороги автобусных линий:")));
        raw_ways(ev, &|w| on.contains(&w.id))
    } else {
        raw_ways(ev, &|w| kind_wanted(w.tag("highway"), opt))
    };
    // roundabouts round enough to be built as rings: their ways left out, the roads that ran
    // onto them ending just outside (they are brought in along the radius when laid)
    let rings: Vec<street_model::Ring> = street_model::rings(&all).into_iter().filter(|r| ev.inside(r.centre)).collect();
    let ways = street_model::without_rings(&all, &rings, RING_GAP);
    let by_id: HashMap<i64, &RawWay> = ways.iter().map(|w| (w.id, w)).collect();
    let mut net = street_model::network_cut(&ways, &cut);
    // (the pieces of the other roundabouts: never made one junction with their neighbours)
    let ring_ways: std::collections::HashSet<i64> = ways.iter().filter(|w| matches!(w.tag("junction"), "roundabout" | "circular")).map(|w| w.id).collect();
    for s in net.streets.iter_mut() {
        s.ring = s.ways.iter().any(|id| ring_ways.contains(id));
    }
    let protected = ways.iter().filter(|w| {
        !matches!(w.tag("bridge"), "" | "no") || !matches!(w.tag("tunnel"), "" | "no") || !matches!(w.tag("layer"), "" | "0")
    }).map(|w| w.id).collect();
    let mut origins = Vec::new();
    let groups = super::compact::compact(&mut net, &protected, &mut origins);
    super::compact::edge(&mut net, ev.clip, &protected, &mut origins);
    if !origins.is_empty() {
        net.merges = net.find_merges();
    }
    if groups > 0 {
        notes.push(format!("{} {groups}", crate::i18n::tr("Groups of short ramps simplified:", "Упрощено групп коротких съездов:")));
    }
    // (a road leaving or joining a roundabout too big to be built as a ring meets its pieces in
    // a junction, not a slip road's long plate: laid along the curving ring, that plate broke up)
    let on_ring = |i: usize| net.streets.get(i).is_some_and(|s| s.ring);
    let merges: Vec<street_model::Merge> = net.merges.iter().filter(|m| !on_ring(m.main_in) && !on_ring(m.main_out)).copied().collect();
    net.merges = merges;
    net.rings = rings;
    let mut lanes = Vec::with_capacity(net.streets.len());
    let mut tagged = 0;
    let mut measured = 0;
    for s in net.streets.iter_mut() {
        let divided = s.median > 0.0;
        let members: Vec<&RawWay> = s.ways.iter().filter_map(|id| by_id.get(id).copied()).collect();
        let highway = members.first().map(|w| w.tag("highway").to_string()).unwrap_or_default();
        // tags: a divided street's two carriageways each say their own (one-way) lanes
        let from_tags = if divided {
            let mut per: Vec<u8> = members.iter().filter_map(|w| tagged_lanes(&w.tags, true).map(|l| l.0)).collect();
            // (the narrower: a carriageway's extra lanes are turning lanes before a junction)
            per.sort_unstable();
            per.first().map(|n| (*n, *n))
        } else {
            members.iter().filter_map(|w| tagged_lanes(&w.tags, s.oneway)).max_by_key(|l| l.0 + l.1)
        };
        let width_tag = members.iter().filter_map(|w| num(w.tag("width"))).fold(None, |a: Option<f64>, b| Some(a.map_or(b, |a| a.max(b))));
        let (f, b, src) = if let Some((f, b)) = from_tags {
            tagged += 1;
            (f, b, Source::Tags)
        } else if let Some(w) = width_tag.filter(|_| !divided) {
            tagged += 1;
            // (the width a street is tagged with is kerb to kerb, its parked cars' lanes in it:
            // never more lanes from it than a road of its kind has, one more on a main road)
            let n = ((w / LANE).round() as u8).max(1);
            let cap = width_lanes_cap(&highway, s.oneway);
            if s.oneway { (n.min(cap), 0, Source::Tags) } else { (n.div_ceil(2).min(cap), (n / 2).clamp(1, cap), Source::Tags) }
        } else if let Some(m) = ev.lidar.as_ref().and_then(|l| measure(l, s)) {
            measured += 1;
            let n = ((m / LANE).round() as u8).max(1);
            if s.oneway { (n, 0, Source::Lidar) } else if divided { let k = n.div_ceil(2).max(1); (k, k, Source::Lidar) } else { (n.div_ceil(2), (n / 2).max(1), Source::Lidar) }
        } else {
            let n = usual_lanes(&highway, divided, s.oneway);
            if s.oneway { (n, 0, Source::Usual) } else { (n, n, Source::Usual) }
        };
        // the street's carriageway width from its lanes (a divided one: both carriageways)
        s.width = (f + b) as f64 * LANE;
        s.lanes = Some((f, b));
        if divided {
            // (the axes are at least the carriageways apart: a median of 1 m at the least)
            s.median = s.median.max(s.width * 0.5 + 1.0);
        }
        lanes.push((f, b, src));
    }
    uniform_sections(&mut net, &mut lanes);
    street_model::smooth_joints(&mut net);
    net.settle_paths();
    if !opt.paths {
        // (what is laid is the path network's pieces: those too)
        net.paths.clear();
        net.path_edges.clear();
        net.path_nodes.clear();
    }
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
    let divided = net.streets.iter().filter(|s| s.median > 0.0).count();
    notes.insert(0, format!(
        "{} {} {}, {divided} {}; {} {tagged}, {} {measured}",
        crate::i18n::tr("Roads:", "Дороги:"),
        net.streets.len(),
        crate::i18n::tr("streets", "улиц"),
        crate::i18n::tr("divided (two carriageways made one)", "с разделителем (две проезжие части — одна дорога)"),
        crate::i18n::tr("lanes from tags", "полосы из тегов"),
        crate::i18n::tr("measured on LiDAR", "измерены по LiDAR"),
    ));
    if !net.rings.is_empty() {
        notes.push(format!("{} {}", crate::i18n::tr("Roundabouts built as rings:", "Кольцевые развязки:"), net.rings.len()));
    }
    if !net.merges.is_empty() {
        notes.push(format!("{} {}", crate::i18n::tr("Slip roads merging:", "Съезды и въезды:"), net.merges.len()));
    }
    let unmarked = net.streets.iter().enumerate().filter_map(|(i, s)| {
        (!s.ways.is_empty() && s.ways.iter().all(|id| by_id.get(id).is_some_and(|w| w.tag("lane_markings") == "no"))).then_some(i)
    }).collect();
    RoadPlan { net, lanes, tracks, notes, unmarked, origins }
}

/// A street's carriageway width measured on the LiDAR surface: across its axis every 10 m, the
/// paved band round the axis whose ground is level (within 6 cm of the axis's own, no kerb step)
/// and has nothing standing on it; the median of the samples. None where the surface does not
/// cover it or the samples disagree.
pub fn measure(l: &Surface, s: &street_model::Street) -> Option<f64> {
    let ax = &s.axis;
    let len: f64 = ax.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    if len < 20.0 {
        return None;
    }
    let mut widths = Vec::new();
    let mut along = 5.0;
    let half = if s.median > 0.0 { s.median * 0.5 } else { 0.0 };
    while along < len - 5.0 {
        let (p, d) = point_at(ax, along);
        along += 10.0;
        let n = DVec2::new(d.y, -d.x);
        // a divided street: one carriageway, beside the axis
        let centre = p + n * half;
        let Some(z0) = l.ground_at(centre) else { continue };
        let reach = |sign: f64| -> Option<f64> {
            let mut last = 0.0;
            let mut x = 0.25;
            while x < 14.0 {
                let q = centre + n * (sign * x);
                let z = l.ground_at(q)?;
                let up = l.height_above_ground_at(q).unwrap_or(0.0);
                if (z - z0).abs() > 0.06 || up > 0.5 {
                    return Some(last);
                }
                last = x;
                x += 0.25;
            }
            Some(last)
        };
        if let (Some(a), Some(b)) = (reach(1.0), reach(-1.0)) {
            let w = a + b;
            if (2.5..30.0).contains(&w) {
                widths.push(w);
            }
        }
    }
    if widths.len() < 3 {
        return None;
    }
    widths.sort_by(|a, b| a.total_cmp(b));
    let m = widths[widths.len() / 2];
    // (they must agree: half of them within 15 % of the median)
    let close = widths.iter().filter(|w| (*w - m).abs() < m * 0.15).count();
    (close * 2 >= widths.len()).then(|| if s.median > 0.0 { m * 2.0 } else { m })
}

use crate::lidar::surface::Surface;

/// The point and direction `s` metres along a polyline.
fn point_at(line: &[DVec2], s: f64) -> (DVec2, DVec2) {
    let mut left = s;
    for w in line.windows(2) {
        let l = (w[1] - w[0]).length();
        if left <= l || l <= 0.0 {
            let d = (w[1] - w[0]).normalize_or_zero();
            return (w[0] + d * left.min(l), d);
        }
        left -= l;
    }
    let n = line.len();
    (line[n - 1], (line[n - 1] - line[n - 2]).normalize_or_zero())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(v: &[(&str, &str)]) -> HashMap<String, String> {
        v.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn lanes_from_tags() {
        assert_eq!(tagged_lanes(&tags(&[("lanes", "4")]), false), Some((2, 2)));
        assert_eq!(tagged_lanes(&tags(&[("lanes", "3"), ("lanes:forward", "2")]), false), Some((2, 1)));
        assert_eq!(tagged_lanes(&tags(&[("lanes", "3")]), true), Some((3, 0)));
        assert_eq!(tagged_lanes(&tags(&[("highway", "primary")]), false), None);
        assert_eq!(usual_lanes("trunk", true, false), 2);
        assert_eq!(usual_lanes("residential", false, false), 1);
        // (a residential street tagged 13.5 m wide, parked cars and all: one lane each way)
        assert_eq!(width_lanes_cap("residential", false), 1);
        assert_eq!(width_lanes_cap("primary", false), 2);
        assert_eq!(width_lanes_cap("primary", true), 3);
        assert_eq!(usual_lanes("primary_link", false, true), 1);
    }

    fn ev(ways: Vec<super::super::osm::Way>) -> Evidence {
        // (a local georef round 0,0: 1 degree of latitude is about 111 km)
        Evidence { osm: super::super::osm::OsmData { ways, ..Default::default() }, georef: crate::geo::Georef::Local { at: DVec2::ZERO, lat: 0.0, lon: 0.0, rot: 0.0 }, clip: (DVec2::splat(-10_000.0), DVec2::splat(10_000.0)), lidar: None }
    }

    fn way(id: i64, t: &[(&str, &str)], pts: &[(f64, f64)], nodes: &[i64]) -> super::super::osm::Way {
        // (metres east and north to degrees near 0,0)
        let k = 1.0 / 111_320.0;
        super::super::osm::Way { id, tags: tags(t), nodes: nodes.to_vec(), pts: pts.iter().map(|p| (p.1 * k, p.0 * k)).collect() }
    }

    #[test]
    fn two_carriageways_tagged_two_lanes_each_are_one_four_lane_road() {
        let e = ev(vec![
            way(1, &[("highway", "primary"), ("oneway", "yes"), ("lanes", "2")], &[(0.0, 0.0), (300.0, 0.0)], &[1, 2]),
            way(2, &[("highway", "primary"), ("oneway", "-1"), ("lanes", "2")], &[(0.0, 16.0), (300.0, 16.0)], &[3, 4]),
        ]);
        let p = plan(&e, &Options::default());
        assert_eq!(p.net.streets.len(), 1, "{:?}", p.net.streets.iter().map(|s| (s.median, s.oneway)).collect::<Vec<_>>());
        assert_eq!((p.lanes[0].0, p.lanes[0].1, p.lanes[0].2), (2, 2, Source::Tags));
        assert!(p.net.streets[0].median > 0.0);
        assert!((p.net.streets[0].width - 4.0 * LANE).abs() < 1e-9);
    }

    #[test]
    fn mapped_crossings_and_signals_are_independent_of_paths() {
        let mut e = ev(vec![
            way(1, &[("highway", "primary")], &[(-120.0, 0.0), (0.0, 0.0), (180.0, 0.0)], &[1, 2, 3]),
            way(2, &[("highway", "secondary"), ("lane_markings", "no")], &[(0.0, 0.0), (0.0, 150.0)], &[2, 4]),
            way(3, &[("highway", "footway"), ("footway", "crossing")], &[(100.0, -6.0), (100.0, 6.0)], &[5, 6]),
        ]);
        for (x, kind, markings) in [(0.0, "traffic_signals", ""), (12.0, "crossing", "zebra"), (60.0, "crossing", "no"), (100.0, "crossing", "zebra")] {
            e.osm.points.push(super::super::osm::Point { at: (0.0, x / 111_320.0), tags: tags(&[("highway", kind), ("crossing:markings", markings)]), ..Default::default() });
        }
        let mut opt = Options { paths: false, crossings: true, ..Default::default() };
        let roads = plan(&e, &opt);
        let j = super::super::junctions::plan(&e, &opt, &roads);
        assert_eq!(roads.unmarked.len(), 1);
        assert_eq!(j.approaches.len(), 1);
        assert_eq!(j.crossings.len(), 1);
        assert_eq!(j.crossing_count(), 2);
        assert_eq!(j.lights.len(), 1);
        opt.crossings = false;
        let off = super::super::junctions::plan(&e, &opt, &roads);
        assert_eq!(off.crossing_count(), 0);
        assert_eq!(j.lights, off.lights);
    }

    #[test]
    fn an_untagged_trunk_pair_gets_two_lanes_each_way() {
        let e = ev(vec![
            way(1, &[("highway", "trunk"), ("oneway", "yes")], &[(0.0, 0.0), (300.0, 0.0)], &[1, 2]),
            way(2, &[("highway", "trunk"), ("oneway", "yes")], &[(300.0, 20.0), (0.0, 20.0)], &[3, 4]),
            way(3, &[("highway", "residential")], &[(0.0, 200.0), (300.0, 200.0)], &[5, 6]),
        ]);
        let p = plan(&e, &Options::default());
        let i = p.net.streets.iter().position(|s| s.median > 0.0).expect("divided");
        assert_eq!((p.lanes[i].0, p.lanes[i].1, p.lanes[i].2), (2, 2, Source::Usual));
        let j = p.net.streets.iter().position(|s| s.median == 0.0).unwrap();
        assert_eq!((p.lanes[j].0, p.lanes[j].1), (1, 1));
    }
}

/// One cross-section along a whole street: the pieces of a street of one name and class take
/// the lanes, median width and sidewalks most of its length has (rounded to half metres), so
/// its pieces are made with one road type and the median and footways run on unbroken instead
/// of stepping where the carriageways happen to be drawn a little further apart, and a turn
/// lane mapped before a junction does not put a junction plate (with stop lines) mid-street.
pub fn uniform_sections(net: &mut street_model::Network, lanes: &mut [(u8, u8, Source)]) {
    fn round_half(x: f64) -> f64 {
        (x * 2.0).round() / 2.0
    }
    fn weighted_median(mut v: Vec<(f64, f64)>) -> Option<f64> {
        v.retain(|(x, w)| x.is_finite() && *w > 0.0);
        if v.is_empty() {
            return None;
        }
        v.sort_by(|a, b| a.0.total_cmp(&b.0));
        let half = v.iter().map(|x| x.1).sum::<f64>() * 0.5;
        let mut acc = 0.0;
        for (x, w) in &v {
            acc += w;
            if acc >= half {
                return Some(*x);
            }
        }
        v.last().map(|x| x.0)
    }
    let len = |s: &street_model::Street| s.axis.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>().max(0.1);
    let mut groups: HashMap<(String, u8, bool, bool, i64), Vec<usize>> = HashMap::new();
    for (i, s) in net.streets.iter().enumerate() {
        let key = (s.name.to_lowercase(), s.class, s.oneway, s.median > 0.0, 0i64);
        // (streets with no name are not known to be one street)
        let key = if s.name.trim().is_empty() { (format!("#{i}"), key.1, key.2, key.3, key.4) } else { key };
        groups.entry(key).or_default().push(i);
    }
    for idx in groups.into_values() {
        // the lanes most of its length has
        let mut by_lanes: HashMap<(u8, u8), f64> = HashMap::new();
        for &i in &idx {
            if let Some(l) = lanes.get(i) {
                *by_lanes.entry((l.0, l.1)).or_default() += len(&net.streets[i]);
            }
        }
        if let Some(((f, b), _)) = by_lanes.into_iter().max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0))) {
            for &i in &idx {
                if let Some(l) = lanes.get_mut(i) {
                    l.0 = f;
                    l.1 = b;
                }
                let s = &mut net.streets[i];
                let half_gap = s.median - s.width * 0.5;
                s.width = (f + b) as f64 * LANE;
                s.lanes = Some((f, b));
                if s.median > 0.0 {
                    s.median = s.width * 0.5 + half_gap.max(1.0);
                }
            }
        }
        let gap = weighted_median(idx.iter().filter(|&&i| net.streets[i].median > 0.0).map(|&i| (net.streets[i].median - net.streets[i].width * 0.5, len(&net.streets[i]))).collect());
        // (one width for both sides: the pieces of a street are not all drawn the same way round)
        let walk = weighted_median(idx.iter().flat_map(|&i| net.streets[i].sidewalk.iter().flatten().map(move |x| (*x, i))).map(|(x, i)| (x, len(&net.streets[i]))).collect());
        for &i in &idx {
            let s = &mut net.streets[i];
            if let Some(g) = gap.filter(|_| s.median > 0.0) {
                s.median = s.width * 0.5 + round_half(g).max(1.0);
            }
            if let Some(w) = walk {
                for k in 0..2 {
                    if s.sidewalk[k].is_some() || s.class < 2 {
                        s.sidewalk[k] = Some(round_half(w));
                    }
                }
            }
        }
    }
}


#[cfg(test)]
mod alongside_tests {
    use super::*;

    fn raw(id: i64, highway: &str, pts: &[(f64, f64)]) -> RawWay {
        RawWay { id, tags: [("highway".to_string(), highway.to_string())].into_iter().collect(), nodes: (0..pts.len() as i64).map(|k| id * 100 + k).collect(), pts: pts.iter().map(|p| DVec2::new(p.0, p.1)).collect() }
    }

    #[test]
    fn a_drive_along_the_kerb_is_left_out_one_going_off_is_kept() {
        let street = raw(1, "residential", &[(0.0, 0.0), (100.0, 0.0)]);
        // (the way into a car park beside the street, 4 m off its axis)
        let beside = raw(2, "service", &[(20.0, 1.0), (30.0, 4.0), (55.0, 5.0)]);
        // (a drive off it, square to it)
        let off = raw(3, "service", &[(60.0, 0.0), (60.0, 40.0)]);
        let got = alongside(&[street, beside, off]);
        assert!(got.contains(&2) && !got.contains(&3), "{got:?}");
    }

    #[test]
    fn only_main_roads_keep_their_roundabout_whole_and_the_paths() {
        let mut ring_a = raw(10, "residential", &[(0.0, 20.0), (20.0, 0.0), (0.0, -20.0)]);
        let mut ring_b = raw(11, "residential", &[(0.0, -20.0), (-20.0, 0.0), (0.0, 20.0)]);
        for r in [&mut ring_a, &mut ring_b] {
            r.tags.insert("junction".into(), "roundabout".into());
        }
        // (the pieces share their ends)
        ring_a.nodes = vec![1, 2, 3];
        ring_b.nodes = vec![3, 4, 1];
        let mut main = raw(1, "primary", &[(20.0, 0.0), (200.0, 0.0)]);
        main.nodes[0] = 2;
        let side = raw(2, "residential", &[(100.0, 0.0), (100.0, 80.0)]);
        let walk = raw(3, "footway", &[(0.0, 50.0), (50.0, 50.0)]);
        let opt = Options { minor_roads: false, residential: false, ..Options::default() };
        let out = not_chosen(&[ring_a, ring_b, main, side, walk], &|w| kind_wanted(w.tag("highway"), &opt));
        assert_eq!(out, [2].into_iter().collect(), "the side street only");
    }

    #[test]
    fn a_stub_off_a_junction_is_left_out_a_dead_end_streets_last_piece_is_not() {
        let mut through = raw(1, "residential", &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)]);
        through.nodes = vec![1, 2, 3];
        let mut stub = raw(2, "residential", &[(50.0, 0.0), (50.0, -12.0)]);
        stub.nodes = vec![2, 20];
        let mut lane = raw(3, "residential", &[(100.0, 0.0), (100.0, 60.0)]);
        lane.nodes = vec![3, 30];
        let mut end = raw(4, "residential", &[(100.0, 60.0), (100.0, 70.0)]);
        end.nodes = vec![30, 40];
        assert_eq!(stubs(&[through, stub, lane, end]), [2].into_iter().collect());
    }

    #[test]
    fn a_turn_across_the_median_is_left_out_a_cross_street_is_not() {
        let one = |id: i64, pts: &[(f64, f64)], nodes: Vec<i64>| {
            let mut w = raw(id, "primary", pts);
            w.tags.insert("oneway".into(), "yes".into());
            w.tags.insert("name".into(), "Linden".into());
            w.nodes = nodes;
            w
        };
        let east = one(1, &[(0.0, 0.0), (50.0, 0.0), (100.0, 0.0)], vec![1, 2, 3]);
        let west = one(2, &[(100.0, 20.0), (50.0, 20.0), (0.0, 20.0)], vec![4, 5, 6]);
        let mut turn = raw(3, "primary_link", &[(50.0, 20.0), (50.0, 0.0)]);
        turn.nodes = vec![5, 2];
        let mut cross = raw(4, "residential", &[(0.0, 20.0), (0.0, 0.0)]);
        cross.nodes = vec![6, 1];
        cross.tags.insert("name".into(), "Other".into());
        assert_eq!(median_crossings(&[east, west, turn, cross]), [3].into_iter().collect());
    }
}

