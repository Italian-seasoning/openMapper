//! The map generator (docs/mapgen.md): a whole map made from OpenStreetMap, LiDAR and terrain
//! data. The sources are read as evidence into one [`Plan`] on a worker thread (plain data, no
//! editor state, the same sources giving the same plan), the plan is shown, and [`lay`] puts it
//! on the map.

pub mod buildings;
pub mod catalogue;
pub mod furniture;
pub mod green;
pub mod ground;
mod compact;
pub mod junctions;
pub mod osm;
pub mod roads;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use glam::DVec2;

use crate::geo::Georef;
use crate::lidar::surface::Surface;

/// What the generator makes, and how.
#[derive(Clone, Debug)]
pub struct Options {
    pub roads: bool,
    /// Which roads are made: motorways, trunk, primary and secondary roads (and their links)...
    pub main_roads: bool,
    /// ...tertiary and unclassified roads...
    pub minor_roads: bool,
    /// ...residential and living streets...
    pub residential: bool,
    /// ...service roads (yards, car parks' ways in, depots).
    pub service_roads: bool,
    /// Only the roads bus and trolleybus lines run on (the kinds above are not asked then): a
    /// roundabout on the way is made whole.
    pub bus_routes: bool,
    /// The lines whose roads are made (their numbers); none: every line's.
    pub bus_lines: Vec<String>,
    /// Junctions of a standard shape (the arms set square or on 15° steps, the corners as
    /// round as the roads' class wants, the roads bent onto them); off: a plate made to the
    /// roads' ends as they lie.
    pub junction_templates: bool,
    /// Footways and paths (not sidewalks: those are part of the roads).
    pub paths: bool,
    /// Railways and tram tracks.
    pub tracks: bool,
    pub buildings: bool,
    pub vegetation: bool,
    pub water: bool,
    pub stops: bool,
    /// The ground made from LiDAR (or left as it is).
    pub terrain: bool,
    /// Traffic keeps left (road markings, stops' sides).
    pub left_hand: bool,
    /// Buildings: the catalogue's models are used where one fits this well (0 none fits ever:
    /// every building made; 1 anything goes).
    pub model_fit: f64,
    /// Buildings no model fits are made (extruded footprints with roofs), else left out.
    pub make_buildings: bool,
    /// Trees: how dense woods are sown where LiDAR does not give the trees (trees a hectare).
    pub forest_density: f64,
    /// The randomness of the choices (models, turns), so a run can be made again exactly.
    pub seed: u64,
    /// Zebra crossings at junctions where OSM has a crossing.
    pub crossings: bool,
    /// Street lamps along the streets (and OSM's own).
    pub lamps: bool,
    /// Trees along residential streets, behind the sidewalk.
    pub street_trees: bool,
    /// Benches, bins, hydrants, bollards, post boxes and bicycle stands OSM has.
    pub furniture: bool,
    /// OSM's fences and walls, with the installation's fence and wall splines.
    pub barriers: bool,
    /// The ground painted by what is there: grass in parks, forest floor in woods, fields.
    pub ground: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            roads: true,
            main_roads: true,
            minor_roads: true,
            residential: true,
            // (yards and car parks' ways in: seldom wanted on a bus map, and the messiest)
            service_roads: false,
            bus_routes: false,
            bus_lines: Vec::new(),
            junction_templates: true,
            paths: true,
            tracks: false,
            buildings: true,
            vegetation: true,
            water: true,
            stops: true,
            terrain: true,
            left_hand: false,
            model_fit: 0.0,
            make_buildings: true,
            forest_density: 400.0,
            seed: 1,
            crossings: true,
            lamps: true,
            street_trees: true,
            furniture: true,
            barriers: true,
            ground: true,
        }
    }
}

/// What the generator reads.
pub struct Evidence {
    pub osm: osm::OsmData,
    pub georef: Georef,
    /// The area made (world metres, the map's tiles that are there or will be).
    pub clip: (DVec2, DVec2),
    pub lidar: Option<Arc<Surface>>,
}

impl Evidence {
    pub fn world(&self, p: osm::LatLon) -> DVec2 {
        self.georef.world(p.0, p.1)
    }

    pub fn inside(&self, p: DVec2) -> bool {
        p.x >= self.clip.0.x && p.y >= self.clip.0.y && p.x <= self.clip.1.x && p.y <= self.clip.1.y
    }
}

/// How far the plan has come (0..1000) and what it is on; cancelled from the window.
#[derive(Default)]
pub struct Progress {
    pub permille: AtomicU32,
    pub step: std::sync::Mutex<String>,
    pub cancel: AtomicBool,
}

impl Progress {
    pub fn set(&self, permille: u32, step: &str) {
        self.permille.store(permille.min(1000), Ordering::Relaxed);
        if let Ok(mut s) = self.step.lock() {
            *s = step.to_string();
        }
    }

    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// An area of water (world rings) with its islands.
#[derive(Clone, Debug)]
pub struct WaterPlan {
    pub outer: Vec<DVec2>,
    pub islands: Vec<Vec<DVec2>>,
}

/// A stop as OSM has it.
#[derive(Clone, Debug)]
pub struct StopPlan {
    pub at: DVec2,
    pub name: String,
    pub tram: bool,
}

/// The map to be made.
#[derive(Default)]
pub struct Plan {
    pub roads: Option<roads::RoadPlan>,
    pub buildings: Vec<buildings::BuildingPlan>,
    pub trees: Vec<green::TreePlan>,
    pub water: Vec<WaterPlan>,
    pub stops: Vec<StopPlan>,
    /// Junctions with traffic lights, and crossings.
    pub junctions: junctions::JunctionPlan,
    /// Street lamps and furniture.
    pub props: Vec<furniture::PropPlan>,
    /// Fences and walls.
    pub barriers: Vec<furniture::BarrierPlan>,
    /// The ground painted by land use.
    pub ground: Vec<ground::GroundPlan>,
    /// What was read and how (said in the window before anything is laid).
    pub notes: Vec<String>,
}

impl Plan {
    /// One line of what it holds.
    pub fn summary(&self) -> String {
        use crate::i18n::tr;
        let (streets, divided) = self.roads.as_ref().map(|r| (r.net.streets.len(), r.net.streets.iter().filter(|s| s.median > 0.0).count())).unwrap_or((0, 0));
        let made = self.buildings.iter().filter(|b| b.model.is_none()).count();
        let mut s = format!(
            "{streets} {} ({divided} {}), {} {} ({made} {}), {} {}, {} {}, {} {}",
            tr("roads", "дорог"),
            tr("divided", "с разделителем"),
            self.buildings.len(),
            tr("buildings", "зданий"),
            tr("made", "сгенерировано"),
            self.trees.len(),
            tr("trees", "деревьев"),
            self.water.len(),
            tr("water areas", "водоёмов"),
            self.stops.len(),
            tr("stops", "остановок"),
        );
        if self.junctions.crossing_count() > 0 {
            s += &format!(", {} {}", self.junctions.crossing_count(), tr("crossings", "переходов"));
        }
        for k in furniture::Prop::ALL {
            let n = self.props.iter().filter(|p| p.kind == k).count();
            if n > 0 {
                s += &format!(", {n} {}", k.label());
            }
        }
        if !self.barriers.is_empty() {
            s += &format!(", {} {}", self.barriers.len(), tr("fences and walls", "заборов и стен"));
        }
        if !self.ground.is_empty() {
            s += &format!(", {} {}", self.ground.len(), tr("ground areas painted", "участков земли окрашено"));
        }
        s
    }
}

/// The plan made from the evidence (pure: a worker thread runs it).
pub fn interpret(ev: &Evidence, opt: &Options, cat: &catalogue::Catalogue, progress: &Progress) -> Plan {
    let mut plan = Plan::default();
    if opt.roads {
        progress.set(50, crate::i18n::tr("Roads", "Дороги"));
        let r = roads::plan(ev, opt);
        plan.notes.extend(r.notes.iter().cloned());
        plan.roads = Some(r);
    }
    if progress.cancelled() {
        return plan;
    }
    // (what the roads take up: nothing else goes there)
    let corridors = plan.roads.as_ref().map(|r| r.corridors()).unwrap_or_default();
    if opt.buildings {
        progress.set(350, crate::i18n::tr("Buildings", "Здания"));
        plan.buildings = buildings::plan(ev, opt, cat, &corridors);
    }
    if progress.cancelled() {
        return plan;
    }
    if opt.water {
        progress.set(550, crate::i18n::tr("Water", "Вода"));
        plan.water = water(ev);
    }
    let footprints: Vec<Vec<DVec2>> = plan.buildings.iter().map(|b| b.outline.clone()).collect();
    let water: Vec<Vec<DVec2>> = plan.water.iter().map(|w| w.outer.clone()).collect();
    let keep = green::Keep { corridors: &corridors, buildings: &footprints, water: &water };
    if opt.vegetation {
        progress.set(650, crate::i18n::tr("Vegetation", "Растительность"));
        plan.trees = green::plan(ev, opt, cat, &keep);
    }
    if progress.cancelled() {
        return plan;
    }
    if let Some(r) = plan.roads.as_ref() {
        progress.set(780, crate::i18n::tr("Crossings", "Переходы"));
        plan.junctions = junctions::plan(ev, opt, r);
    }
    if opt.lamps || opt.furniture || opt.street_trees {
        progress.set(830, crate::i18n::tr("Street lamps, furniture and street trees", "Фонари, уличная мебель и деревья вдоль улиц"));
        let (props, mut avenue) = furniture::plan(ev, opt, cat, plan.roads.as_ref(), &keep);
        plan.props = props;
        // (a street tree where a tree of the woods or OSM's own stands already is left out)
        avenue.retain(|t| !plan.trees.iter().any(|o| (o.at - t.at).length() < 4.0));
        plan.trees.extend(avenue);
    }
    if opt.barriers {
        plan.barriers = furniture::barriers(ev, plan.roads.as_ref());
    }
    if opt.ground {
        progress.set(900, crate::i18n::tr("Ground", "Земля"));
        plan.ground = ground::plan(ev);
    }
    if opt.stops {
        plan.stops = stops(ev);
        // (a tram stop without its tracks, and a stop by a road not made, would stand alone)
        plan.stops.retain(|s| !s.tram || opt.tracks);
        if let Some(r) = plan.roads.as_ref().filter(|_| opt.bus_routes || !(opt.main_roads && opt.minor_roads && opt.residential && opt.service_roads)) {
            plan.stops.retain(|s| r.net.streets.iter().any(|st| st.axis.windows(2).any(|w| crate::roads::dist_to_segment(s.at, w[0], w[1]) < 25.0)));
        }
    }
    progress.set(1000, crate::i18n::tr("Plan ready", "План готов"));
    plan
}

/// Water areas: `natural=water`, `water=*`, `waterway=riverbank`, `landuse=reservoir|basin`.
fn water(ev: &Evidence) -> Vec<WaterPlan> {
    let w = |p: &osm::LatLon| ev.world(*p);
    ev.osm
        .areas
        .iter()
        .filter(|a| a.tag("natural") == "water" || !a.tag("water").is_empty() || a.tag("waterway") == "riverbank" || matches!(a.tag("landuse"), "reservoir" | "basin"))
        .flat_map(|a| {
            let islands: Vec<Vec<DVec2>> = a.inner.iter().map(|r| r.iter().map(w).collect()).collect();
            a.outer.iter().map(move |r| WaterPlan { outer: r.iter().map(w).collect(), islands: islands.clone() }).collect::<Vec<_>>()
        })
        .filter(|p| p.outer.iter().any(|q| ev.inside(*q)))
        .collect()
}

/// Bus, trolleybus and tram stops (a platform and its stop position count once).
fn stops(ev: &Evidence) -> Vec<StopPlan> {
    let mut out: Vec<StopPlan> = Vec::new();
    for p in &ev.osm.points {
        let bus = p.tag("highway") == "bus_stop" || (p.tag("public_transport") == "platform" && (p.tag("bus") == "yes" || p.tag("trolleybus") == "yes"));
        let tram = p.tag("railway") == "tram_stop" || (p.tag("public_transport") == "platform" && p.tag("tram") == "yes");
        if !bus && !tram {
            continue;
        }
        let at = ev.world(p.at);
        if !ev.inside(at) {
            continue;
        }
        let name = p.tag("name").to_string();
        // (the same stop drawn twice, as a node and as a platform)
        if out.iter().any(|s| (s.at - at).length() < 15.0 && s.name == name) {
            continue;
        }
        out.push(StopPlan { at, name, tram });
    }
    out
}

/// What laying the plan made.
#[derive(Debug, Default, Clone)]
pub struct Report {
    pub roads: usize,
    pub junctions: usize,
    /// Of them, of a standard shape.
    pub templates: usize,
    pub buildings: usize,
    pub made_models: usize,
    pub trees: usize,
    pub water: usize,
    pub stops: usize,
    /// Rails and tram tracks laid (pieces).
    pub tracks: usize,
    /// Street lamps and furniture put.
    pub props: usize,
    /// Fences and walls laid (pieces).
    pub barriers: usize,
    /// Ground texels painted.
    pub painted: usize,
    pub tiles_added: usize,
    pub problems: Vec<String>,
}

impl Report {
    /// One line of what was laid (the toast after Generate).
    pub fn text(&self) -> String {
        use crate::i18n::tr;
        let mut t = format!("{} {} · {} {} · {} {} · {} {} · {} {}", tr("Roads:", "Дорог:"), self.roads, tr("junctions:", "перекрёстков:"), self.junctions, tr("buildings:", "зданий:"), self.buildings, tr("trees:", "деревьев:"), self.trees, tr("stops:", "остановок:"), self.stops);
        for (n, label) in [(self.props, tr("lamps and furniture:", "фонарей и мебели:")), (self.barriers, tr("fences and walls:", "заборов и стен:")), (self.tracks, tr("tracks:", "путей:")), (self.made_models, tr("buildings made:", "зданий сгенерировано:"))] {
            if n > 0 {
                t += &format!(" · {label} {n}");
            }
        }
        if self.painted > 0 {
            t += &format!(" · {}", tr("ground painted by land use", "земля окрашена по землепользованию"));
        }
        if let Some(p) = self.problems.first() {
            t += &format!(" · {p}");
        }
        t
    }
}

pub use lay::lay;

mod lay;
