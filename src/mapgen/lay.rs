//! The plan put on the map, in the order a mapper works: the ground (LiDAR), water, the roads
//! with their junctions (the ground follows them), buildings, vegetation, stops. Everything is
//! one undo step; what could not be laid is said in the report.

use glam::DVec2;
use omsi_map::MapObject;

use super::{Options, Plan, Report};
use crate::assets::Assets;
use crate::doc::{tile_of, tile_origin};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::library::{Category, Library};

/// Lay `plan` on the editor's map. `made` gives the model made for a building with none from
/// the catalogue (its file as the map names it), or None to leave it out.
pub fn lay(ed: &mut Editor, assets: &mut Assets, roots: &crate::install::Roots, lib: &Library, plan: &Plan, opt: &Options, cat: &super::catalogue::Catalogue, lidar: Option<&crate::lidar::surface::Surface>, made: &mut dyn FnMut(&super::buildings::BuildingPlan) -> Option<String>) -> Report {
    let mut rep = Report::default();
    if ed.doc.is_none() {
        return rep;
    }
    let mark = ed.history.mark();
    // 1. the ground
    if opt.terrain {
        if let Some(l) = lidar {
            let c = crate::lidar::terrain::coarse(l, &crate::lidar::terrain::Lay::default());
            let doc = ed.doc.as_mut().unwrap();
            ed.history.begin(tr("Ground from LiDAR", "Рельеф по LiDAR"));
            crate::lidar::terrain::apply(doc, &mut ed.history, &c);
            ed.history.commit();
        }
    }
    // 2. water
    if !plan.water.is_empty() {
        let areas: Vec<Vec<DVec2>> = plan.water.iter().map(|w| w.outer.clone()).collect();
        let islands: Vec<Vec<DVec2>> = plan.water.iter().flat_map(|w| w.islands.iter().cloned()).collect();
        let doc = ed.doc.as_mut().unwrap();
        rep.water = crate::osm_water::apply(doc, &mut ed.history, &areas, &islands, 1.5);
    }
    // 3. roads and junctions: each street's own type made with the road maker from its cross-section
    if let Some(r) = &plan.roads {
        let path = lib.assets.iter().find(|a| a.category == Category::Paths).map(|a| a.rel.clone()).unwrap_or_default();
        match (&cat.asphalt, &cat.paving) {
            (Some(asph), pave) => {
                let pave = pave.clone().unwrap_or_else(|| asph.clone());
                let types = crate::editor::StreetTypes {
                    road: Default::default(),
                    path,
                    choices: Vec::new(),
                    make: Some((asph.clone(), pave)),
                    apron: None,
                    paved: Vec::new(),
                    heights: None,
                    lights: plan.junctions.lights.clone(),
                    unmarked: r.unmarked.clone(),
                    approaches: plan.junctions.approaches.clone(),
                    midblock: plan.junctions.midblock.clone(),
                    crossings: plan.junctions.crossings.clone(),
                    templates: opt.junction_templates.then(|| roots.clone()),
                    minis: plan.junctions.minis.clone(),
                };
                let sr = ed.build_streets(assets, &r.net, &types);
                rep.roads = sr.pieces;
                rep.junctions = sr.plates;
                rep.templates = sr.templates;
                for w in sr.not_templates.iter().take(40) {
                    log::info!("junction not of a standard shape at {w}");
                }
                rep.problems.extend(sr.skipped.into_iter().take(20));
            }
            _ => rep.problems.push(tr("No asphalt texture was found in the installation's Texture folder: roads were left out", "В папке Texture установки не найдена текстура асфальта: дороги не построены").into()),
        }
    }
    // rails and tram tracks: each kind with its track spline, cut to the map's tiles
    if let Some(r) = plan.roads.as_ref().filter(|r| !r.tracks.is_empty()) {
        let tiles: std::collections::HashSet<_> = ed.doc.as_ref().map(|d| d.tiles.keys().copied().collect()).unwrap_or_default();
        let mut list = Vec::new();
        for (pts, tram) in &r.tracks {
            let class = if *tram { crate::osm::Class::Tram } else { crate::osm::Class::Rail };
            for run in pts.split(|p| !tiles.contains(&tile_of(*p))).filter(|run| run.len() >= 2) {
                list.push(crate::osm::Road { class, oneway: false, points: run.to_vec() });
            }
        }
        let types: Vec<(crate::osm::Class, String)> = [(crate::osm::Class::Tram, &cat.tram_track), (crate::osm::Class::Rail, &cat.rail_track)].into_iter().filter_map(|(c, t)| t.clone().map(|t| (c, t))).collect();
        if types.is_empty() {
            rep.problems.push(tr("No track spline in the catalogue: rails and tram tracks were left out", "В каталоге нет сплайна путей: рельсы и трамвайные пути не построены").into());
        } else if !list.is_empty() {
            let (n, _) = ed.build_osm(assets, &list, &types, None);
            rep.tracks = n;
        }
    }
    // 4. buildings, 5. vegetation, 6. stops: objects put straight into their tiles
    ed.history.begin(tr("Map generator: objects", "Генератор карты: объекты"));
    if let Some(doc) = ed.doc.as_ref() {
        let keys: Vec<_> = doc.tiles.keys().copied().collect();
        for k in keys {
            ed.history.touch_tile(doc, k);
        }
        ed.history.touch_global(doc);
    }
    for b in &plan.buildings {
        let (rel, at, heading) = match &b.model {
            Some(p) => (p.rel.clone(), p.at, p.heading),
            None => match made(b) {
                Some(rel) => {
                    rep.made_models += 1;
                    // (a made model's origin is its footprint's first corner, north up)
                    (rel, b.outline[0], 0.0)
                }
                None => continue,
            },
        };
        if put(ed, roots, &rel, at, heading, 1.0) {
            rep.buildings += 1;
        }
    }
    for t in &plan.trees {
        if put(ed, roots, &t.rel, t.at, t.heading, t.scale) {
            rep.trees += 1;
        }
    }
    // street lamps and furniture: the installation's model of each kind (a lamp made by
    // openMapper where it has none: it glows and lights the ground at night)
    let made_lamp = (!plan.props.is_empty() && !cat.props.iter().any(|(k, _)| *k == super::furniture::Prop::Lamp)).then(|| made_street_lamp(roots)).flatten();
    for (i, p) in plan.props.iter().enumerate() {
        let models: Vec<&String> = cat.props.iter().filter(|(k, _)| *k == p.kind).map(|(_, r)| r).collect();
        let rel = match (p.kind, models.as_slice()) {
            // (one lamp model along every street, as a town has them)
            (super::furniture::Prop::Lamp, [first, ..]) => (*first).clone(),
            (_, []) if p.kind == super::furniture::Prop::Lamp => match &made_lamp {
                Some(r) => r.clone(),
                None => continue,
            },
            (_, []) => continue,
            (_, many) => many[(super::buildings::chance(i as i64, opt.seed, 51) * many.len() as f64) as usize % many.len()].clone(),
        };
        if put(ed, roots, &rel, p.at, p.heading, 1.0) {
            rep.props += 1;
        }
    }
    // fences and walls: each run along its line, straight from corner to corner, cut to the
    // map's tiles (a wall stands in for a fence the installation has none of, and back)
    if let Some(doc) = ed.doc.as_mut() {
        use super::furniture::Barrier;
        for b in &plan.barriers {
            let Some(file) = (match b.kind {
                Barrier::Fence => cat.fence.as_ref().or(cat.wall.as_ref()),
                Barrier::Wall => cat.wall.as_ref().or(cat.fence.as_ref()),
            }) else {
                continue;
            };
            let runs: Vec<Vec<DVec2>> = b.line.split(|p| !doc.tiles.contains_key(&tile_of(*p))).filter(|r| r.len() >= 2).map(|r| r.to_vec()).collect();
            for run in runs {
                let segs: Vec<crate::roads::Seg> = run.windows(2).filter(|w| (w[1] - w[0]).length() > 0.3).map(|w| crate::roads::Seg { start: w[0], heading: crate::roads::heading_of(w[1] - w[0]), length: (w[1] - w[0]).length(), radius: 0.0 }).collect();
                if segs.is_empty() {
                    continue;
                }
                if let Ok(made) = crate::ed_author::lay_chain_in(doc, file, &segs, None, None, 0.0) {
                    rep.barriers += made.len();
                }
            }
        }
    }
    ed.history.commit();
    // the ground painted by land use, each kind on its own layer
    if !plan.ground.is_empty() {
        rep.painted = paint_ground(ed, plan, cat);
    }
    if opt.stops && !plan.stops.is_empty() {
        let bus: Vec<(DVec2, String)> = plan.stops.iter().filter(|s| !s.tram).map(|s| (s.at, s.name.clone())).collect();
        let tram: Vec<(DVec2, String)> = plan.stops.iter().filter(|s| s.tram).map(|s| (s.at, s.name.clone())).collect();
        if let Some(rel) = &cat.bus_stop {
            rep.stops += ed.place_osm_stops(assets, &bus, rel);
        }
        if let Some(rel) = &cat.tram_stop {
            rep.stops += ed.place_osm_stops(assets, &tram, rel);
        }
    }
    ed.history.merge_since(mark, tr("Map generator", "Генератор карты"));
    rep
}

/// One object put on the map where its tile is (none: left out). Whether it was put. A scale
/// other than 1 puts a scaled copy of the type (in steps of a tenth, so a wood has few of them).
fn put(ed: &mut Editor, roots: &crate::install::Roots, rel: &str, at: DVec2, heading: f64, scale: f64) -> bool {
    let step = (scale * 10.0).round() / 10.0;
    let file = if (step - 1.0).abs() > 0.05 { crate::scaled::variant(roots, rel, glam::DVec3::splat(step)).unwrap_or_else(|_| rel.to_string()) } else { rel.to_string() };
    let Some(doc) = ed.doc.as_mut() else { return false };
    let k = tile_of(at);
    if !doc.tiles.contains_key(&k) {
        return false;
    }
    let id = doc.new_id();
    let org = tile_origin(k);
    let o = MapObject { file, id, pos: [at.x - org.x, at.y - org.y, 0.0], rot: [heading, 0.0, 0.0], ..Default::default() };
    let t = doc.tiles.get_mut(&k).unwrap();
    t.tile.objects.push(o);
    t.touch_content();
    true
}

/// The street lamp openMapper makes (`crate::signal_maker`), saved once in the content folder;
/// how the map names it.
fn made_street_lamp(roots: &crate::install::Roots) -> Option<String> {
    let rel = "Sceneryobjects\\openMapper\\Props\\StreetLamp\\StreetLamp.sco".to_string();
    if !roots.resolve(&rel).is_file() {
        crate::editable::save(roots, &rel, &crate::signal_maker::street_lamp()).map_err(|e| log::warn!("street lamp: {e}")).ok()?;
    }
    Some(rel)
}

/// The plan's ground areas painted, each kind on the layer of its texture (a layer added
/// where the map has none of that kind). How many texels were painted.
fn paint_ground(ed: &mut Editor, plan: &Plan, cat: &super::catalogue::Catalogue) -> usize {
    use super::ground::Ground;
    let Some(doc) = ed.doc.as_mut() else { return 0 };
    let mut painted = 0;
    for kind in Ground::ALL {
        let areas: Vec<&super::ground::GroundPlan> = plan.ground.iter().filter(|g| g.kind == kind).collect();
        if areas.is_empty() {
            continue;
        }
        let name_has = |t: &str| {
            let l = t.to_lowercase();
            kind.words().iter().any(|w| l.contains(w))
        };
        // the layer: one the map has of this kind (not its base ground), else a new one
        let layer = match doc.global.ground_textures.iter().skip(1).position(|g| name_has(&g.texture)) {
            Some(i) => i + 1,
            None => {
                let Some((_, tex)) = cat.grounds.iter().find(|(k, _)| *k == kind) else { continue };
                ed.history.begin(tr("Ground layer for the map generator", "Слой земли для генератора карты"));
                ed.history.touch_global(doc);
                doc.global.ground_textures.push(omsi_map::GroundTex { texture: tex.clone(), detail_texture: "Texture\\noise_low.bmp".into(), params: [8.0, 16.0, 4.0] });
                doc.sync_mask_slots();
                ed.history.commit();
                doc.global.ground_textures.len() - 1
            }
        };
        let boxes: Vec<(DVec2, DVec2)> = areas.iter().map(|a| a.bbox()).collect();
        let keys: Vec<_> = doc.tiles.keys().copied().filter(|k| {
            let (lo, hi) = (tile_origin(*k), tile_origin(*k) + DVec2::splat(crate::doc::tile_size()));
            boxes.iter().any(|(a, b)| a.x < hi.x && a.y < hi.y && b.x > lo.x && b.y > lo.y)
        }).collect();
        painted += crate::autopaint::paint_where(doc, &mut ed.history, layer, tr("Ground by land use", "Земля по землепользованию"), &keys, |k, _, p| {
            let w = tile_origin(k) + p;
            let hit = areas.iter().zip(&boxes).any(|(a, (lo, hi))| w.x >= lo.x && w.y >= lo.y && w.x <= hi.x && w.y <= hi.y && a.contains(w));
            if hit { 1.0 } else { 0.0 }
        });
    }
    painted
}
