//! A GTFS [`Plan`] put onto the map: its stops put down at the kerb of the road beside them
//! (or a stop the map has there used), then a line for each route, a trip for each way
//! through the stops with the feed's running times, and tours with the feed's departures.
//! All of it one undo step.

use std::path::{Path, PathBuf};

use glam::DVec2;
use omsi_map::MapObject;
use omsi_timetable::{Tour, TourTrip, TripProfile};

use super::Plan;
use crate::assets::Assets;
use crate::doc::{tile_of, tile_origin, TileKey};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::roads;
use crate::timetable::network::{Files, Network};
use crate::timetable::route;

/// How the plan is put onto the map.
#[derive(Debug, Clone)]
pub struct Options {
    /// The stop object (catalogue path).
    pub stop_object: String,
    /// Each stop at the kerb of the nearest road going its trips' way; a stop with none
    /// within 25 m is left out. Off: each where the feed has it, facing its trips' way.
    pub at_road: bool,
    /// Lines, trips and tours made too.
    pub lines: bool,
    /// The days the tours of each of the plan's days run on (OMSI's bits).
    pub masks: Vec<i32>,
    /// Minutes a bus has at the end of a trip before its next one, at the least.
    pub turn: f32,
}

/// What came of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Report {
    pub placed: usize,
    /// Stops the map had there already, used for the trips.
    pub reused: usize,
    /// Left out: no road within reach.
    pub no_road: usize,
    /// Left out: off the map (or too near its edge).
    pub outside: usize,
    pub lines: usize,
    pub trips: usize,
    /// Trips whose way along the roads was found (the rest are named in the Lines window).
    pub routed: usize,
    pub tours: usize,
    pub departures: usize,
}

impl Report {
    /// The report in a line, for the toast.
    pub fn text(&self) -> String {
        let mut t = format!("{} {}", tr("Stops placed:", "Остановок поставлено:"), self.placed);
        if self.reused > 0 {
            t += &format!(" · {} {}", tr("already there:", "уже были:"), self.reused);
        }
        if self.no_road > 0 {
            t += &format!(" · {} {}", tr("no road near:", "нет дороги рядом:"), self.no_road);
        }
        if self.outside > 0 {
            t += &format!(" · {} {}", tr("off the map:", "вне карты:"), self.outside);
        }
        if self.lines + self.trips > 0 {
            t += &format!(" · {} {} · {} {} ({} {}) · {} {} · {} {}", tr("lines:", "линий:"), self.lines, tr("trips:", "рейсов:"), self.trips, tr("found their way:", "с путём:"), self.routed, tr("tours:", "выходов:"), self.tours, tr("departures:", "отправлений:"), self.departures);
        }
        t
    }
}

/// The smallest turn between two headings (degrees).
fn turn(a: f64, b: f64) -> f64 {
    ((a - b + 540.0).rem_euclid(360.0) - 180.0).abs()
}

/// Put the plan onto the open map. `roots` are the folders models are looked for in
/// (content, then OMSI's), `omsi` the OMSI folder (for the depot's vehicles).
pub fn apply(ed: &mut Editor, assets: &mut Assets, roots: Vec<PathBuf>, omsi: &Path, plan: &Plan, o: &Options) -> Report {
    let mut r = Report { outside: plan.outside, ..Default::default() };
    let Some(doc) = ed.doc.as_ref() else { return r };
    let mark = ed.history.mark();
    // the stops: the map's own (where they stand, facing which way) and the new ones
    let mut stood: Vec<(i64, DVec2, f64)> = doc.tiles.iter().flat_map(|(k, t)| t.tile.objects.iter().filter(|o| o.flag == 7 && o.extra.len() >= 4).map(move |o| (o.id, tile_origin(*k) + DVec2::new(o.pos[0], o.pos[1]), o.rot[0]))).collect();
    let mut ids: Vec<Option<i64>> = vec![None; plan.stops.len()];
    ed.history.begin(tr("Stops from GTFS", "Остановки из GTFS"));
    for (i, s) in plan.stops.iter().enumerate() {
        let travel = (s.travel.length_squared() > 1e-9).then(|| roads::heading_of(s.travel));
        let (at, heading) = if o.at_road {
            match ed.stop_spot(assets, s.at, 25.0, travel) {
                Some(x) => x,
                None => {
                    r.no_road += 1;
                    continue;
                }
            }
        } else {
            (s.at, travel.unwrap_or(0.0))
        };
        // (a stop the map has there, facing the same way, serves)
        if let Some(e) = stood.iter().find(|e| (e.1 - at).length() < 10.0 && turn(e.2, heading) < 90.0) {
            ids[i] = Some(e.0);
            r.reused += 1;
            continue;
        }
        let k: TileKey = tile_of(at);
        let Some(doc) = ed.doc.as_mut() else { break };
        if !doc.tiles.contains_key(&k) {
            r.outside += 1;
            continue;
        }
        ed.history.touch_tile(doc, k);
        let id = doc.new_id();
        let org = tile_origin(k);
        let label = if s.name.trim().is_empty() { tr("Stop", "Остановка").to_string() } else { s.name.trim().to_string() };
        let obj = MapObject { file: o.stop_object.clone(), id, pos: [at.x - org.x, at.y - org.y, 0.0], rot: [heading, 0.0, 0.0], extra: crate::stops::StopSettings::new_strings(&label, Default::default()), flag: 7, ..Default::default() };
        let t = doc.tiles.get_mut(&k).unwrap();
        t.tile.objects.push(obj);
        t.touch_content();
        stood.push((id, at, heading));
        ids[i] = Some(id);
        r.placed += 1;
    }
    if r.placed == 0 {
        ed.history.cancel();
    } else if let Some(doc) = ed.doc.as_ref() {
        ed.history.touch_global(doc);
        ed.history.commit();
    }
    if o.lines && !plan.departures.is_empty() {
        lines(ed, roots, omsi, plan, &ids, o, &mut r);
    }
    ed.history.merge_since(mark, tr("Import GTFS", "Импорт GTFS"));
    r
}

/// The lines, their trips and their tours, through the map's stops `ids` (one for each of
/// the plan's stops, none where it was left out).
fn lines(ed: &mut Editor, roots: Vec<PathBuf>, omsi: &Path, plan: &Plan, ids: &[Option<i64>], o: &Options, r: &mut Report) {
    let Some(doc) = ed.doc.as_mut() else { return };
    let before = crate::history::Snapshot { global: Some((doc.global.clone(), doc.order.clone())), timetable: Some(doc.timetable.clone()), traffic: Some(doc.traffic.clone()), ..Default::default() };
    // every stop of the map in the timetable's list
    let all: Vec<(TileKey, i64)> = doc.tiles.iter().flat_map(|(k, t)| t.tile.objects.iter().filter(|o| o.flag == 7 && o.extra.len() >= 4).map(move |o| (*k, o.id))).collect();
    let entries = crate::timetable::stop_entries(doc, &all);
    doc.timetable.sync_stops(entries);
    let mut files = Files::new(roots);
    let net = Network::build(doc, &mut files);
    // each pattern's trip, and the place among its stops the trip starts at
    let mut line_names: Vec<Option<String>> = vec![None; plan.lines.len()];
    let mut trip_of: Vec<Option<(String, usize)>> = Vec::with_capacity(plan.patterns.len());
    for p in &plan.patterns {
        // (its stops that were put down, none twice in a row)
        let mut kept: Vec<usize> = Vec::new();
        let mut map_ids: Vec<i64> = Vec::new();
        for (i, s) in p.stops.iter().enumerate() {
            if let Some(id) = ids[*s] {
                if map_ids.last() != Some(&id) {
                    kept.push(i);
                    map_ids.push(id);
                }
            }
        }
        if map_ids.len() < 2 {
            trip_of.push(None);
            continue;
        }
        let line = match &line_names[p.line] {
            Some(l) => l.clone(),
            None => {
                let l = doc.timetable.add_line(&crate::osm_lines::file_name(&plan.lines[p.line].name));
                r.lines += 1;
                line_names[p.line] = Some(l.clone());
                l
            }
        };
        let terminus = &plan.stops[*p.stops.last().unwrap()].name;
        let name = crate::osm_lines::file_name(&format!("{line}_{}", if terminus.trim().is_empty() { p.headsign.as_str() } else { terminus.as_str() }));
        let (trip, way) = route::add_trip(doc, &mut files, &net, &line, &name, &map_ids);
        r.trips += 1;
        if way.is_ok() {
            r.routed += 1;
        }
        // the running times: each stop's fixed as the feed has it
        if let Some(t) = doc.timetable.trip_mut(&trip) {
            let n = kept.len();
            t.profiles = p
                .profiles
                .iter()
                .enumerate()
                .map(|(k, times)| {
                    let base = times[kept[0]];
                    let rel: Vec<f32> = kept.iter().map(|i| (times[*i] - base).max(0.0)).collect();
                    let total = rel[n - 1].max(1.0);
                    let mut prof = TripProfile { name: if k == 0 { "standard".into() } else { format!("{total} min") }, factor: total, ..Default::default() };
                    for (j, m) in rel.iter().enumerate().take(n - 1).skip(1) {
                        crate::timetable::set_stop_time(&mut prof, n, j, Some(*m));
                    }
                    prof
                })
                .collect();
        }
        trip_of.push(Some((trip, kept[0])));
    }
    if r.trips == 0 {
        return;
    }
    // the tours, each with the map's depot
    if doc.traffic.depots().next().is_none() {
        crate::ui_timetable::add_depot(doc);
    }
    let depot = doc.traffic.depots().next().map(|d| d.name.clone()).unwrap_or_default();
    for (li, name) in line_names.iter().enumerate() {
        let Some(name) = name else { continue };
        let mut made = Vec::new();
        for (di, mask) in o.masks.iter().enumerate() {
            for chain in super::tours(plan, li, di, o.turn, 400.0) {
                let trips: Vec<TourTrip> = chain
                    .iter()
                    .filter_map(|d| {
                        let dep = &plan.departures[*d];
                        let (trip, first) = trip_of[dep.pattern].as_ref()?;
                        let at = plan.patterns[dep.pattern].profiles[dep.profile][*first];
                        Some(TourTrip { trip: trip.clone(), profile: dep.profile as i32, departure: dep.start + at })
                    })
                    .collect();
                if trips.is_empty() {
                    continue;
                }
                r.departures += trips.len();
                made.push(Tour { number: (made.len() + 1).to_string(), ai_group: depot.clone(), extra: mask.to_string(), trips });
            }
        }
        r.tours += made.len();
        if let Some(l) = doc.timetable.lines.iter_mut().find(|l| &l.name == name) {
            l.tours.extend(made);
        }
        doc.timetable.touch_line(name);
    }
    crate::traffic::fill_named_groups(&mut doc.traffic, omsi);
    // (the map's own depot files learn the new lines' destinations, stops and routes)
    crate::ui_hof::follow_lines(doc);
    ed.history.push_snapshot(tr("Lines from GTFS", "Линии из GTFS"), before);
}
