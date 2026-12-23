//! `generate`: the map generator (`crate::mapgen`) run on the open map, as the Real place
//! window runs it: an OpenStreetMap file read, the plan worked out, laid as one undo step.

use std::time::{Duration, Instant};

use glam::DVec2;
use serde_json::{json, Value};

use super::{Args, Server};
use crate::doc::{tile_origin, tile_size};

impl Server {
    pub fn generate(&mut self, a: Args) -> Result<Value, String> {
        let file = a.str("file").ok_or("`file` is needed: an Overpass JSON answer or an .osm file")?;
        // (placed on the Earth here: the anchor at tile 0,0)
        if let (Some(lat), Some(lon)) = (a.f64("lat"), a.f64("lon")) {
            let dir = self.ed.doc.as_ref().ok_or("no map")?.dir.clone();
            let mut g = crate::geo::GeoFile::load(&dir);
            g.anchor = Some(crate::geo::Anchor::new([0, 0], lat, lon));
            std::fs::create_dir_all(dir.join("openMapper")).map_err(|e| e.to_string())?;
            g.save(&dir).map_err(|e| e.to_string())?;
        }
        let georef = self.georef().ok_or("the map is not placed on the Earth: give `lat` and `lon`")?;
        let osm = crate::mapgen::osm::parse_file(std::path::Path::new(file))?;
        let doc = self.ed.doc.as_ref().ok_or("no map")?;
        let clip = doc.tiles.keys().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), k| (a.min(tile_origin(*k)), b.max(tile_origin(*k) + DVec2::splat(tile_size()))));
        let dir = doc.dir.clone();
        let mut opt = crate::mapgen::Options::default();
        for (k, v) in [("roads", &mut opt.roads), ("main_roads", &mut opt.main_roads), ("minor_roads", &mut opt.minor_roads), ("residential", &mut opt.residential), ("service_roads", &mut opt.service_roads), ("bus_routes", &mut opt.bus_routes), ("junction_templates", &mut opt.junction_templates), ("tracks", &mut opt.tracks), ("paths", &mut opt.paths), ("buildings", &mut opt.buildings), ("vegetation", &mut opt.vegetation), ("water", &mut opt.water), ("stops", &mut opt.stops), ("terrain", &mut opt.terrain), ("make_buildings", &mut opt.make_buildings), ("crossings", &mut opt.crossings), ("lamps", &mut opt.lamps), ("street_trees", &mut opt.street_trees), ("furniture", &mut opt.furniture), ("barriers", &mut opt.barriers), ("ground", &mut opt.ground)] {
            if let Some(b) = a.bool(k) {
                *v = b;
            }
        }
        opt.model_fit = a.f64("model_fit").unwrap_or(0.0).clamp(0.0, 1.0);
        opt.bus_lines = a.strings("bus_lines");
        // the catalogue, read as the window reads it
        let mut reader = crate::mapgen::catalogue::Reader::default();
        reader.start(&self.lib, &self.roots.omsi);
        let start = Instant::now();
        while !reader.poll(&mut self.assets) && start.elapsed() < Duration::from_secs(180) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let cat = reader.cat.clone();
        let path = crate::lidar::surface::path_of(&dir);
        let lidar = path.exists().then(|| crate::lidar::surface::Surface::load(&path).ok()).flatten().map(std::sync::Arc::new);
        let ev = crate::mapgen::Evidence { osm, georef, clip, lidar: lidar.clone() };
        let progress = crate::mapgen::Progress::default();
        let t0 = Instant::now();
        let plan = crate::mapgen::interpret(&ev, &opt, &cat, &progress);
        let planned = t0.elapsed().as_secs_f64();
        let map = dir.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "Shared".into());
        let made = if opt.make_buildings { crate::building_gen::Made::for_plan(&self.roots, &map, &plan.buildings, opt.seed) } else { Default::default() };
        let roots = self.roots.clone();
        let rep = crate::mapgen::lay(&mut self.ed, &mut self.assets, &roots, &self.lib, &plan, &opt, &cat, lidar.as_deref(), &mut |b| made.get(b));
        self.settle();
        Ok(json!({
            "plan": plan.summary(),
            "notes": plan.notes,
            "catalogue": { "buildings": cat.buildings.len(), "trees": cat.trees.len(), "asphalt": cat.asphalt.as_ref().map(|p| p.display().to_string()), "tram_track": cat.tram_track, "rail_track": cat.rail_track },
            "laid": { "roads": rep.roads, "junctions": rep.junctions, "standard_junctions": rep.templates, "buildings": rep.buildings, "made_models": rep.made_models, "trees": rep.trees, "props": rep.props, "barriers": rep.barriers, "ground_texels": rep.painted, "water": rep.water, "stops": rep.stops, "tracks": rep.tracks },
            "problems": rep.problems,
            "seconds": { "plan": planned, "all": t0.elapsed().as_secs_f64() },
        }))
    }
}
