//! Traffic rules that belong to a road type: a speed limit, the traffic density and who may
//! drive on its lanes, for all its lanes at once and for each one by itself (by the number of
//! its `[path]` in the `.sli`, which a path rule counts), kept with the junction styles in
//! `openMapper\road_styles.json` of the content folder. Roads of the type get them as `[rule]`s
//! when they are built, and the Road types window puts them on every road of the type already
//! on the map. A road type of the road maker with a bus pocket has its pocket's lane for buses
//! only from the start.
//!
//! Which roads were built the history tells: a kept step that brought a spline (an IDCode that
//! was not on the tiles it changed) gives it its type's rules, unless it came with rules of its
//! own (a piece cut off a road, a parallel copy, a road drawn on from another's end: they keep
//! what that road has, set by its type or by hand) or it goes on from a road of its type that
//! has none (a knife cut of a road built before its type had rules: the road stays alike, and
//! "Apply to all roads of this type" gives them to all of it). A road only reshaped keeps its
//! IDCode and its rules.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use omsi_map::MapRule;
use serde::{Deserialize, Serialize};

use crate::doc::TileKey;
use crate::editor::Editor;
use crate::i18n::tr;
use crate::path_rules::{Pick, Which};
use crate::road_maker::RoadSpec;

/// Who may drive on a lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vehicles {
    All,
    NoTrucks,
    NoCars,
    /// `bus` with `no_cars`, as OMSI 2's editor writes "buses only".
    BusesOnly,
}

impl Vehicles {
    pub const EVERY: [Vehicles; 4] = [Vehicles::All, Vehicles::NoTrucks, Vehicles::NoCars, Vehicles::BusesOnly];

    pub fn name(self) -> &'static str {
        match self {
            Vehicles::All => tr("All", "Все"),
            Vehicles::NoTrucks => tr("No trucks", "Без грузовиков"),
            Vehicles::NoCars => tr("No cars", "Без легковых"),
            Vehicles::BusesOnly => tr("Buses only", "Только автобусы"),
        }
    }

    /// Its rules on a path (kind, value).
    fn rules(self) -> &'static [(&'static str, f64)] {
        match self {
            Vehicles::All => &[],
            Vehicles::NoTrucks => &[("trucks", 0.0)],
            Vehicles::NoCars => &[("no_cars", 0.0)],
            Vehicles::BusesOnly => &[("bus", 0.0), ("no_cars", 0.0)],
        }
    }
}

/// The rules of one lane, or of all of a road type's lanes. A thing not set (None) is not
/// written: the lane is as OMSI makes it, or as the road has it.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LaneRules {
    /// km/h.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// Times the map's traffic.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicles: Option<Vehicles>,
}

impl LaneRules {
    pub fn is_empty(&self) -> bool {
        *self == LaneRules::default()
    }

    /// This lane's own, and the type's for what it does not set.
    fn over(&self, all: &LaneRules) -> LaneRules {
        LaneRules { speed: self.speed.or(all.speed), density: self.density.or(all.density), vehicles: self.vehicles.or(all.vehicles) }
    }
}

/// A road type's traffic rules: for all its lanes (its paths for cars), and for some lanes by
/// themselves, by path number.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TypeRules {
    pub all: LaneRules,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub lanes: BTreeMap<i32, LaneRules>,
}

impl TypeRules {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty() && self.lanes.values().all(LaneRules::is_empty)
    }

    /// The rules a road type of the road maker starts with: its bus pocket's lane for buses only.
    pub fn for_spec(spec: &RoadSpec) -> TypeRules {
        TypeRules { all: LaneRules::default(), lanes: bus_paths(spec).into_iter().map(|p| (p, LaneRules { vehicles: Some(Vehicles::BusesOnly), ..Default::default() })).collect() }
    }

    /// What each path of a road with these `paths` (kind, way, as its `.sli` lists them) is
    /// given: its paths for cars the settings for all lanes, a lane set by itself its own over
    /// those (whatever its kind). Mirrored or not, a number is the same lane: a mirrored spline
    /// only runs its lanes the other way. A road type not known has only its lanes set by
    /// themselves.
    pub fn per_path(&self, paths: &[(i32, i32)]) -> Vec<(i32, LaneRules)> {
        let mut nums: BTreeSet<i32> = Pick { which: Which::All, kinds: [true, false, false] }.paths(paths, false).into_iter().collect();
        nums.extend(self.lanes.keys().copied().filter(|n| *n >= 0 && (paths.is_empty() || (*n as usize) < paths.len())));
        nums.into_iter().map(|p| (p, self.lanes.get(&p).copied().unwrap_or_default().over(&self.all))).filter(|(_, r)| !r.is_empty()).collect()
    }

    /// Put on a road's `rules`: on each path, each thing set (the speed, the density, the
    /// vehicles) in place of the road's rules of its kinds. Its other rules (priority, a chrono
    /// folder's `[kill_rule]`) stay.
    pub fn apply(&self, rules: &mut Vec<MapRule>, paths: &[(i32, i32)]) {
        for (p, r) in self.per_path(paths) {
            let mut put = |kinds: &[&str], with: &[(&str, f64)]| {
                rules.retain(|q| q.kill || q.path_index != p || !kinds.contains(&q.kind.as_str()));
                rules.extend(with.iter().map(|(kind, value)| MapRule { path_index: p, kind: kind.to_string(), value: *value, extra: 0.0, kill: false }));
            };
            if let Some(v) = r.speed {
                put(&["speedlimit"], &[("speedlimit", v)]);
            }
            if let Some(v) = r.density {
                put(&["trafficdensity"], &[("trafficdensity", v)]);
            }
            if let Some(v) = r.vehicles {
                put(&["trucks", "no_cars", "bus"], v.rules());
            }
        }
    }
}

/// The numbers of a road maker type's bus lanes among its `[path]`s, in the order `RoadSpec::sli`
/// writes them: the left footway, the lanes against the road, those with it, the pocket's, the
/// right footway.
pub fn bus_paths(spec: &RoadSpec) -> Vec<i32> {
    if spec.pocket <= 0.0 {
        return Vec::new();
    }
    let left = (spec.footway_left() > 0.0) as i32;
    vec![left + spec.lanes_back as i32 + spec.lanes_fwd as i32]
}

/// The rules that keep a path for buses (a bus bay's lane).
pub fn buses_only(path: i32) -> Vec<MapRule> {
    let mut rules = Vec::new();
    TypeRules { lanes: BTreeMap::from([(path, LaneRules { vehicles: Some(Vehicles::BusesOnly), ..Default::default() })]), ..Default::default() }.apply(&mut rules, &[]);
    rules
}

/// A road type's paths (kind, way): from the catalogue, else from its model if loaded.
pub fn paths_of(lib: &crate::library::Library, assets: &mut crate::assets::Assets, rel: &str) -> Option<Vec<(i32, i32)>> {
    if let Some(a) = lib.find(rel).filter(|a| !a.spline_paths.is_empty()) {
        return Some(a.spline_paths.clone());
    }
    assets.spline(rel).map(|m| m.def.paths.iter().map(|p| (p.kind, p.direction)).collect())
}

/// The same rules, in whatever order.
fn same(a: &[MapRule], b: &[MapRule]) -> bool {
    let key = |r: &MapRule| (r.path_index, r.kind.clone(), r.kill, r.value.to_bits(), r.extra.to_bits());
    let (mut a, mut b): (Vec<_>, Vec<_>) = (a.iter().map(key).collect(), b.iter().map(key).collect());
    a.sort();
    b.sort();
    a == b
}

impl Editor {
    /// The roads the steps kept since the last call built get their road type's rules (see the
    /// module's comment), and its rows of objects; called each frame and after each edit of
    /// the agent. How many got rules.
    pub fn rules_to_built(&mut self, paths: &mut dyn FnMut(&str) -> Option<Vec<(i32, i32)>>) -> usize {
        self.history.watch_built = self.road_styles.wants_built();
        let built = self.history.take_built();
        // (and their type's rows of objects, see `crate::road_type_rows`)
        self.rows_to_built(&built);
        if built.is_empty() || self.road_styles.rules.is_empty() {
            return 0;
        }
        let Some(doc) = self.doc.as_mut() else { return 0 };
        // the splines brought, and those of them with a type that has rules and none of their own
        let mut new: HashSet<i64> = HashSet::new();
        let mut wanting: Vec<(TileKey, i64)> = Vec::new();
        for (tiles, before) in &built {
            for k in tiles {
                let Some(t) = doc.tiles.get(k) else { continue };
                for s in t.tile.splines.iter().filter(|s| !s.deleted && !before.contains(&s.id)) {
                    if new.insert(s.id) && s.rules.is_empty() && self.road_styles.rules(&s.file).is_some() {
                        wanting.push((*k, s.id));
                    }
                }
            }
        }
        if wanting.is_empty() {
            return 0;
        }
        // (the roads they go on from, that were there before: their type and whether they have rules)
        let links: HashSet<i64> = wanting.iter().filter_map(|(k, id)| doc.spline(*k, *id)).flat_map(|s| [s.prev_id, s.next_id]).filter(|l| *l != 0 && !new.contains(l)).collect();
        let mut old: HashMap<i64, (String, bool)> = HashMap::new();
        if !links.is_empty() {
            for t in doc.tiles.values() {
                for s in t.tile.splines.iter().filter(|s| !s.deleted && links.contains(&s.id)) {
                    old.insert(s.id, (s.file.to_lowercase(), s.rules.is_empty()));
                }
            }
        }
        let mut known: HashMap<String, Vec<(i32, i32)>> = HashMap::new();
        let mut n = 0;
        for (k, id) in wanting {
            let Some(s) = doc.spline(k, id) else { continue };
            let file = s.file.to_lowercase();
            if [s.prev_id, s.next_id].iter().any(|l| old.get(l).map(|(f, bare)| *f == file && *bare).unwrap_or(false)) {
                continue;
            }
            let Some(r) = self.road_styles.rules(&file) else { continue };
            let p = known.entry(file.clone()).or_insert_with(|| paths(&file).unwrap_or_default());
            let mut rules = Vec::new();
            r.apply(&mut rules, p);
            if rules.is_empty() {
                continue;
            }
            let Some(t) = doc.tiles.get_mut(&k) else { continue };
            if let Some(s) = t.tile.splines.iter_mut().find(|s| s.id == id && !s.deleted) {
                s.rules = rules;
                n += 1;
            }
            t.touch_content();
            self.history.changed_after(k);
        }
        if n > 0 {
            log::info!("traffic rules of their road type on {n} road pieces built");
        }
        n
    }

    /// The road type's rules put on every road of it on the map, in one step of the history.
    /// How many pieces changed.
    pub fn type_rules_to_all(&mut self, rel: &str, paths: &[(i32, i32)]) -> usize {
        let Some(r) = self.road_styles.rules(rel).cloned() else { return 0 };
        let Some(doc) = self.doc.as_mut() else { return 0 };
        self.history.begin(tr("Traffic rules of a road type", "Правила движения типа дороги"));
        let keys: Vec<TileKey> = doc.tiles.keys().copied().collect();
        let mut n = 0;
        for k in keys {
            let changes: Vec<(usize, Vec<MapRule>)> = doc.tiles[&k]
                .tile
                .splines
                .iter()
                .enumerate()
                .filter(|(_, s)| !s.deleted && s.file.eq_ignore_ascii_case(rel))
                .filter_map(|(i, s)| {
                    let mut rules = s.rules.clone();
                    r.apply(&mut rules, paths);
                    (!same(&rules, &s.rules)).then_some((i, rules))
                })
                .collect();
            if changes.is_empty() {
                continue;
            }
            self.history.touch_tile(doc, k);
            let t = doc.tiles.get_mut(&k).unwrap();
            for (i, rules) in changes {
                t.tile.splines[i].rules = rules;
                n += 1;
            }
            t.touch_content();
        }
        self.history.commit();
        n
    }

    /// A road type the road maker wrote: its bus lanes for buses only, unless it has rules
    /// already (kept in the content folder's road styles).
    pub fn note_made_type(&mut self, rel: &str, spec: &RoadSpec) {
        let r = TypeRules::for_spec(spec);
        if r.is_empty() || self.road_styles.rules(rel).is_some() {
            return;
        }
        self.road_styles.set_rules(rel, r);
        self.history.watch_built = self.road_styles.wants_built();
        if let Some(content) = &self.content_dir {
            if let Err(e) = self.road_styles.save(content) {
                log::warn!("road styles: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::Sel;
    use crate::road_maker::Styles;
    use omsi_map::MapSpline;

    /// A footway, a lane against the road, two with it, a bus pocket's lane, a footway.
    const AVENUE: [(i32, i32); 6] = [(1, 2), (0, 1), (0, 0), (0, 0), (0, 0), (1, 2)];

    fn rule(path: i32, kind: &str, value: f64) -> MapRule {
        MapRule { path_index: path, kind: kind.into(), value, extra: 0.0, kill: false }
    }

    fn of(rules: &[MapRule], path: i32) -> Vec<(String, f64)> {
        let mut v: Vec<(String, f64)> = rules.iter().filter(|r| r.path_index == path && !r.kill).map(|r| (r.kind.clone(), r.value)).collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    fn avenue_rules() -> TypeRules {
        let mut r = TypeRules { all: LaneRules { speed: Some(50.0), vehicles: Some(Vehicles::NoTrucks), ..Default::default() }, ..Default::default() };
        r.lanes.insert(4, LaneRules { vehicles: Some(Vehicles::BusesOnly), ..Default::default() });
        r.lanes.insert(1, LaneRules { speed: Some(30.0), density: Some(0.5), ..Default::default() });
        r
    }

    #[test]
    fn rules_land_on_the_lanes_by_their_path_numbers() {
        let mut rules = Vec::new();
        avenue_rules().apply(&mut rules, &AVENUE);
        // the footways get none
        assert!(of(&rules, 0).is_empty() && of(&rules, 5).is_empty());
        assert_eq!(of(&rules, 1), vec![("speedlimit".into(), 30.0), ("trafficdensity".into(), 0.5), ("trucks".into(), 0.0)]);
        assert_eq!(of(&rules, 2), vec![("speedlimit".into(), 50.0), ("trucks".into(), 0.0)]);
        // the bus lane: buses only in place of no trucks, the type's speed
        assert_eq!(of(&rules, 4), vec![("bus".into(), 0.0), ("no_cars".into(), 0.0), ("speedlimit".into(), 50.0)]);
        // a lane number the road type does not have is left out
        let mut r = avenue_rules();
        r.lanes.insert(9, LaneRules { speed: Some(10.0), ..Default::default() });
        let mut more = Vec::new();
        r.apply(&mut more, &AVENUE);
        assert!(same(&more, &rules));
    }

    #[test]
    fn put_again_they_replace_their_kinds_and_leave_the_rest() {
        let mut rules = vec![rule(2, "speedlimit", 70.0), rule(2, "priority", 1.0), rule(4, "trucks", 0.0), MapRule { kill: true, ..rule(2, "speedlimit", 60.0) }];
        let r = avenue_rules();
        r.apply(&mut rules, &AVENUE);
        let once = rules.clone();
        r.apply(&mut rules, &AVENUE);
        assert!(same(&once, &rules), "a second time changes nothing");
        assert_eq!(of(&rules, 2), vec![("priority".into(), 1.0), ("speedlimit".into(), 50.0), ("trucks".into(), 0.0)]);
        assert!(rules.iter().any(|q| q.kill));
        assert!(!of(&rules, 4).iter().any(|(k, _)| k == "trucks"));
        // all vehicles takes the limits on who may drive away; a thing not set stays as it is
        let all = TypeRules { all: LaneRules { vehicles: Some(Vehicles::All), ..Default::default() }, ..Default::default() };
        all.apply(&mut rules, &AVENUE);
        assert_eq!(of(&rules, 2), vec![("priority".into(), 1.0), ("speedlimit".into(), 50.0)]);
    }

    #[test]
    fn a_road_maker_types_bus_pocket_is_for_buses_only() {
        let dir = std::env::temp_dir().join(format!("om-road-rules-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tex = dir.join("a.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([80, 80, 80, 255])).save(&tex).unwrap();
        let spec = RoadSpec { name: "Pocket".into(), lanes_fwd: 2, lanes_back: 1, pocket: 3.0, footway: 2.0, roadway_tex: tex.clone(), footway_tex: tex, ..Default::default() };
        let content = dir.join("content");
        spec.write(&content).unwrap();
        let s = omsi_scenery::Spline::load(&content.join("Splines/openMapper/Pocket.sli")).unwrap();
        // the path the rules name is the pocket's lane: a car lane past the roadway's right edge
        let bus = bus_paths(&spec);
        assert_eq!(bus.len(), 1);
        let p = &s.paths[bus[0] as usize];
        assert!(p.kind == 0 && p.start[0] > spec.roadway_width() / 2.0, "{:?}", p.start);
        let paths: Vec<(i32, i32)> = s.paths.iter().map(|p| (p.kind, p.direction)).collect();
        let mut rules = Vec::new();
        TypeRules::for_spec(&spec).apply(&mut rules, &paths);
        assert_eq!(rules.iter().map(|r| r.path_index).collect::<BTreeSet<_>>(), BTreeSet::from([bus[0]]));
        assert!(TypeRules::for_spec(&RoadSpec::default()).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rules_keep_in_the_road_styles_and_old_files_load() {
        let dir = std::env::temp_dir().join(format!("om-road-rules-styles-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("openMapper")).unwrap();
        // a file of 0.3.3: styles and pieces only
        std::fs::write(dir.join("openMapper/road_styles.json"), "{\"styles\": {\"splines\\\\a.sli\": {\"corner\": 2.0, \"lights\": true, \"crossings\": false, \"junctions\": true}}, \"pieces\": {}}").unwrap();
        let mut st = Styles::load(&dir);
        assert!(st.get("Splines\\A.sli").lights);
        assert!(st.rules.is_empty() && st.rules("splines\\a.sli").is_none());
        st.set_rules("Splines\\A.sli", avenue_rules());
        st.set_rules("Splines\\B.sli", TypeRules::default());
        st.save(&dir).unwrap();
        let back = Styles::load(&dir);
        assert_eq!(back.rules("splines\\a.sli"), Some(&avenue_rules()));
        assert_eq!(back.rules.len(), 1, "a type without rules is not kept");
        assert!(back.get("splines\\a.sli").lights);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A map with a road of the avenue type, the editor on it, its type's rules set.
    fn editor_with_road(rules_on_road: Vec<MapRule>) -> Editor {
        let mut doc = crate::selection::tests::flat_map(1);
        let t = doc.tiles.get_mut(&(0, 0)).unwrap();
        t.tile.splines.push(MapSpline { file: "Splines\\openMapper\\Avenue.sli".into(), id: 1, pos: [100.0, 50.0, 0.0], length: 60.0, rules: rules_on_road, ..Default::default() });
        let mut ed = Editor::default();
        ed.open(doc);
        ed.road_styles.set_rules("Splines\\openMapper\\Avenue.sli", avenue_rules());
        // (the frame before the edits: the history starts telling what is built)
        ed.rules_to_built(&mut |_| Some(AVENUE.to_vec()));
        ed
    }

    fn rules(ed: &Editor, id: i64) -> Vec<MapRule> {
        ed.doc.as_ref().unwrap().find_spline(id).unwrap().1.rules.clone()
    }

    #[test]
    fn a_parallel_copy_gets_its_types_rules_mirrored_or_not_and_one_undo_takes_it_back() {
        for mirror in [false, true] {
            let mut ed = editor_with_road(Vec::new());
            ed.doc.as_mut().unwrap().tiles.get_mut(&(0, 0)).unwrap().tile.splines[0].mirror = mirror;
            ed.set_selection(vec![Sel::Spline((0, 0), 1)]);
            ed.parallel_copy(12.0);
            assert_eq!(ed.rules_to_built(&mut |_| Some(AVENUE.to_vec())), 1);
            let copy = match ed.selection()[0] {
                Sel::Spline(_, id) => id,
                _ => unreachable!(),
            };
            assert_ne!(copy, 1);
            let mut want = Vec::new();
            avenue_rules().apply(&mut want, &AVENUE);
            // (a mirrored spline's lane #4 is still the bus lane: the numbers do not change)
            assert!(same(&rules(&ed, copy), &want), "mirror {mirror}");
            assert_eq!(of(&rules(&ed, copy), 4)[0].0, "bus");
            // the road it was copied from was not built: it stays as it was
            assert!(rules(&ed, 1).is_empty());
            // nothing more the next frame
            assert_eq!(ed.rules_to_built(&mut |_| Some(AVENUE.to_vec())), 0);
            ed.undo();
            assert!(ed.doc.as_ref().unwrap().find_spline(copy).is_none());
            ed.redo();
            assert!(same(&rules(&ed, copy), &want), "the redo brings the rules back");
        }
    }

    #[test]
    fn rules_set_by_hand_stay_when_the_road_is_reshaped_or_cut() {
        let hand = vec![rule(2, "speedlimit", 20.0)];
        let mut ed = editor_with_road(hand.clone());
        // reshaped: the same IDCode
        ed.set_spline_end((0, 0), 1, true, Some(3.0), None);
        ed.history.commit();
        assert_eq!(ed.rules_to_built(&mut |_| Some(AVENUE.to_vec())), 0);
        assert_eq!(rules(&ed, 1), hand);
        // cut: the new half carries the road's rules, which stay
        ed.cut_spline((0, 0), 1, 30.0);
        assert_eq!(ed.rules_to_built(&mut |_| Some(AVENUE.to_vec())), 0);
        let half = ed.doc.as_ref().unwrap().spline((0, 0), 1).unwrap().next_id;
        assert_eq!(rules(&ed, half), hand);
        assert_eq!(rules(&ed, 1), hand);
        // a road without rules cut in two stays alike
        let mut ed = editor_with_road(Vec::new());
        ed.cut_spline((0, 0), 1, 30.0);
        assert_eq!(ed.rules_to_built(&mut |_| Some(AVENUE.to_vec())), 0);
        let half = ed.doc.as_ref().unwrap().spline((0, 0), 1).unwrap().next_id;
        assert!(rules(&ed, half).is_empty());
    }

    #[test]
    fn a_stock_road_type_is_left_alone() {
        let mut ed = editor_with_road(Vec::new());
        ed.doc.as_mut().unwrap().tiles.get_mut(&(0, 0)).unwrap().tile.splines[0].file = "Splines\\Stock\\street.sli".into();
        ed.set_selection(vec![Sel::Spline((0, 0), 1)]);
        ed.parallel_copy(12.0);
        assert_eq!(ed.rules_to_built(&mut |_| Some(AVENUE.to_vec())), 0);
        assert!(ed.doc.as_ref().unwrap().tiles[&(0, 0)].tile.splines.iter().all(|s| s.rules.is_empty()));
        assert_eq!(ed.type_rules_to_all("Splines\\Stock\\street.sli", &AVENUE), 0);
    }

    #[test]
    fn apply_to_all_sets_every_road_of_the_type_in_one_step() {
        let mut ed = editor_with_road(vec![rule(2, "speedlimit", 70.0), rule(0, "priority", 1.0)]);
        let t = ed.doc.as_mut().unwrap().tiles.get_mut(&(0, 0)).unwrap();
        for id in [2, 3] {
            t.tile.splines.push(MapSpline { file: "splines\\openmapper\\avenue.sli".into(), id, pos: [20.0 * id as f64, 150.0, 0.0], length: 30.0, ..Default::default() });
        }
        t.tile.splines.push(MapSpline { file: "Splines\\other.sli".into(), id: 4, pos: [10.0, 10.0, 0.0], length: 30.0, ..Default::default() });
        assert_eq!(ed.type_rules_to_all("Splines\\openMapper\\Avenue.sli", &AVENUE), 3);
        assert_eq!(of(&rules(&ed, 1), 2), vec![("speedlimit".into(), 50.0), ("trucks".into(), 0.0)]);
        assert_eq!(of(&rules(&ed, 1), 0), vec![("priority".into(), 1.0)]);
        assert!(rules(&ed, 4).is_empty());
        // again: nothing to change
        assert_eq!(ed.type_rules_to_all("Splines\\openMapper\\Avenue.sli", &AVENUE), 0);
        ed.undo();
        assert_eq!(rules(&ed, 1), vec![rule(2, "speedlimit", 70.0), rule(0, "priority", 1.0)]);
        assert!(rules(&ed, 2).is_empty() && rules(&ed, 3).is_empty());
    }
}
