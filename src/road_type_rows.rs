//! Rows of objects that belong to a road type: trees, street lights, bollards or any object of
//! the catalogue beside a lane or an edge of it, and the car parks of its parking lanes, kept
//! with the junction styles in `openMapper\road_styles.json` of the content folder. Every road
//! of the type gets them as rows of objects along it (`[splineAttachement]` rows, as "Objects
//! along a road" lays them, see [`crate::rows`]) when it is built, and the Road types window
//! lays them anew on every road of the type already on the map.
//!
//! A row stands at a place across the road type (`x`, metres right of its line), worked out
//! from what it is put beside: the spline's line, a lane (its `[path]`'s number) or the left or
//! right edge of what is drawn. A mirrored road has it on the other side, turned round, as its
//! lanes are. The rows laid are found again on the roads by their object and their place across
//! (with those a row had before it was changed or taken away), so laying them anew replaces
//! them and leaves the rows put on by hand.
//!
//! Which roads were built the history tells, as it does for the traffic rules (see
//! [`crate::road_rules`]): a road brought by an edit gets its type's rows, unless it has them
//! already (a parallel copy), it goes on from a road of its type that has none (a knife cut of
//! a road built before its type had rows: the road stays alike, and laying them on all roads
//! of the type gives them to all of it) or it is a piece cut off a road whose rows run on over
//! it.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use omsi_map::SplineAttachment;
use serde::{Deserialize, Serialize};

use crate::doc::{Document, Sel, TileKey};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::rows::{RowParams, Step};
use crate::sli::Sli;

/// What a row is put beside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// The spline's line.
    #[default]
    Line,
    /// A lane, by the number of its `[path]`.
    Path(i32),
    /// The left or right edge of what is drawn.
    Left,
    Right,
}

/// A row of objects of a road type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TypeRow {
    /// The object (`Sceneryobjects\...\x.sco`).
    pub object: String,
    pub anchor: Anchor,
    /// From what it is put beside, to the right of the road type's way (m).
    pub offset: f64,
    /// Where that is across the road type (m right of its line), as last worked out.
    pub x: f64,
    /// Between two objects (m).
    pub step: f64,
    /// Above the road's line (m).
    pub height: f64,
    /// The objects' own heading against the road's (degrees).
    pub turn: f64,
    /// Lean with the road's gradient and cant.
    pub tilt: bool,
    /// A second row on the other side, turned round.
    pub both: bool,
    /// Kept free at each end of a road (m).
    pub margin: f64,
    /// The car parks of a parking lane: kept by the parking lanes of the `.sli`.
    pub parking: bool,
}

impl Default for TypeRow {
    fn default() -> Self {
        TypeRow { object: String::new(), anchor: Anchor::Line, offset: 0.0, x: 0.0, step: 25.0, height: 0.0, turn: 0.0, tilt: false, both: false, margin: 5.0, parking: false }
    }
}

/// How far apart the car parks of a parking lane stand (m): a car and room to pull out, as the
/// Game logic tool's rows of car parks are laid.
pub const PARKING_STEP: f64 = 5.5;

/// A row laid once, to find it on the roads again: its object and its place across.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub object: String,
    pub x: f64,
    pub height: f64,
}

impl Mark {
    /// Whether row `a` on a spline (mirrored or not) is this one.
    fn is(&self, a: &SplineAttachment, mirror: bool) -> bool {
        let x = if mirror { -self.x } else { self.x };
        a.file.eq_ignore_ascii_case(&self.object) && (a.offset[0] - x).abs() < 0.05 && (a.offset[1] - self.height).abs() < 0.05
    }
}

impl TypeRow {
    /// The rows it lays, as marks: itself, and its turned round copy on the other side.
    fn marks(&self) -> Vec<Mark> {
        let mut v = vec![Mark { object: self.object.clone(), x: self.x, height: self.height }];
        if self.both && self.x.abs() > 1e-6 {
            v.push(Mark { object: self.object.clone(), x: -self.x, height: self.height });
        }
        v
    }

    /// Where it stands across a road type of cross-section `sec` (None: the lane it is put
    /// beside is not there).
    pub fn place(&self, sec: &Section) -> Option<f64> {
        let base = match self.anchor {
            Anchor::Line => 0.0,
            Anchor::Path(p) => *sec.paths.get(usize::try_from(p).ok()?)?,
            Anchor::Left => sec.left,
            Anchor::Right => sec.right,
        };
        Some(crate::sli::edit::tidy(base + self.offset))
    }
}

/// A road type's rows, and the marks of rows it had before (to take them off the roads).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TypeRows {
    pub rows: Vec<TypeRow>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub retired: Vec<Mark>,
}

impl TypeRows {
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty() && self.retired.is_empty()
    }

    /// Every row it lays and laid, as marks.
    pub fn marks(&self) -> Vec<Mark> {
        self.rows.iter().flat_map(TypeRow::marks).chain(self.retired.iter().cloned()).collect()
    }

    /// Row `old` changed or taken away: its marks are kept, to take it off the roads, unless a
    /// row it has now lays it.
    pub fn retire(&mut self, old: &TypeRow) {
        let now: Vec<Mark> = self.rows.iter().flat_map(TypeRow::marks).collect();
        for m in old.marks() {
            if !now.contains(&m) && !self.retired.contains(&m) {
                self.retired.push(m);
            }
        }
        // (a few dozen at most: the oldest go)
        let n = self.retired.len();
        if n > 64 {
            self.retired.drain(..n - 64);
        }
    }

    /// Each row's place worked out again from the cross-section (the road type was changed);
    /// whether one moved.
    pub fn refresh(&mut self, sec: &Section) -> bool {
        let mut moved = false;
        for i in 0..self.rows.len() {
            let r = &self.rows[i];
            if r.parking {
                continue;
            }
            if let Some(x) = r.place(sec).filter(|x| (x - r.x).abs() > 1e-4) {
                let old = r.clone();
                self.rows[i].x = x;
                self.retire(&old);
                moved = true;
            }
        }
        moved
    }

    /// The car parks of the parking lanes `lanes` (place across, height, the way the lane beside
    /// it runs: 0 with the spline, 1 against it): a row of `car_park` for each one that has
    /// none, and the rows of parking lanes no longer there taken away. Whether it changed.
    pub fn sync_parking(&mut self, lanes: &[(f64, f64, i32)], car_park: Option<&str>) -> bool {
        let mut changed = false;
        let gone: Vec<TypeRow> = self.rows.iter().filter(|r| r.parking && !lanes.iter().any(|l| (l.0 - r.x).abs() < 0.05)).cloned().collect();
        if !gone.is_empty() {
            self.rows.retain(|r| !gone.contains(r));
            for r in &gone {
                self.retire(r);
            }
            changed = true;
        }
        for &(x, h, way) in lanes {
            if self.rows.iter().any(|r| r.parking && (r.x - x).abs() < 0.05) {
                continue;
            }
            let Some(object) = car_park else { continue };
            // (a car's front the way the traffic beside it runs)
            let turn = if way == 1 { 180.0 } else { 0.0 };
            self.rows.push(TypeRow { object: object.to_string(), anchor: Anchor::Line, offset: x, x, step: PARKING_STEP, height: h, turn, tilt: true, both: false, margin: 3.0, parking: true });
            changed = true;
        }
        changed
    }
}

/// What a row is put beside in a road type: its lanes' places across (by `[path]` number)
/// and the edges of what is drawn.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Section {
    pub paths: Vec<f64>,
    /// The kinds of the lanes (0 street, 1 footway, 2 rail), by number.
    pub kinds: Vec<i32>,
    pub left: f64,
    pub right: f64,
}

impl Section {
    pub fn of(s: &Sli) -> Section {
        let xs = || s.profiles.iter().flat_map(|p| p.pts.iter().map(|q| q.x));
        let (left, right) = (xs().fold(f64::INFINITY, f64::min), xs().fold(f64::NEG_INFINITY, f64::max));
        Section { paths: s.paths.iter().map(|p| p.x).collect(), kinds: s.paths.iter().map(|p| p.kind).collect(), left: if left.is_finite() { left } else { 0.0 }, right: if right.is_finite() { right } else { 0.0 } }
    }

    pub fn read(path: &Path) -> Option<Section> {
        std::fs::read(path).ok().map(|b| Section::of(&Sli::from_bytes(&b)))
    }
}

/// The parking lanes of a cross-section, for their rows of car parks: (place across, height
/// of its surface, the way its nearest street lane runs).
pub fn parking_lanes(s: &Sli) -> Vec<(f64, f64, i32)> {
    crate::road_kinds::lanes_of(s)
        .into_iter()
        .filter(|l| l.kind == crate::road_kinds::Kind::Parking)
        .map(|l| {
            let x = crate::sli::edit::tidy((l.x0 + l.x1) / 2.0);
            let way = s.paths.iter().filter(|p| p.kind == 0).min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs())).map(|p| p.dir).unwrap_or(if x < 0.0 { 1 } else { 0 });
            (x, l.h, way)
        })
        .collect()
}

/// The rows for a chain of roads of a type: on each run of it where the cross-section lies the
/// same way along the chain (a road walked against its way or mirrored has it turned round),
/// each row at its place across.
fn plan(doc: &Document, chain: &[Step], rows: &[TypeRow]) -> Vec<(TileKey, i64, SplineAttachment)> {
    let mut out = Vec::new();
    let sign = |st: &Step| {
        let mirror = doc.spline(st.key, st.id).map(|s| s.mirror).unwrap_or(false);
        if st.reversed != mirror { -1.0 } else { 1.0 }
    };
    let mut start = 0;
    while start < chain.len() {
        let g = sign(&chain[start]);
        let mut end = start + 1;
        while end < chain.len() && sign(&chain[end]) == g {
            end += 1;
        }
        for r in rows.iter().filter(|r| !r.object.trim().is_empty() && r.step > 0.0) {
            // (the place across the way the chain is walked, the turn as `rows::plan` takes it)
            let p = RowParams { interval: r.step.max(0.5), offset: g * r.x, both: r.both, stagger: false, margin_start: r.margin.max(0.0), margin_end: r.margin.max(0.0), height: r.height, turn: r.turn + if g < 0.0 { 180.0 } else { 0.0 }, tilt: r.tilt };
            out.extend(crate::rows::plan(doc, &chain[start..end], &r.object, &p));
        }
        start = end;
    }
    out
}

/// Lay planned rows along `chains`, the splines whose chain distance the game would refuse
/// them by given the one their tile's links say. Inside an open history step whose tiles hold
/// them. How many rows, and how many objects.
fn lay(doc: &mut Document, chains: &[Vec<Step>], rows: Vec<(TileKey, i64, SplineAttachment)>) -> (usize, usize) {
    for (k, id, to) in crate::rows::chain_repairs(doc, chains) {
        crate::rows::set_chain_offset(doc, k, id, to);
    }
    let objects = crate::rows::objects_in(&rows);
    (crate::rows::add(doc, rows), objects)
}

/// The rows on spline `id` of tile `k` that are a type's (by `marks`): their places in the list.
fn type_rows_on(doc: &Document, k: TileKey, id: i64, marks: &[Mark]) -> Vec<usize> {
    let Some(t) = doc.tiles.get(&k) else { return Vec::new() };
    let Some(s) = t.tile.splines.iter().find(|s| s.id == id && !s.deleted) else { return Vec::new() };
    crate::rows::rows_on(doc, k, id).into_iter().filter(|i| marks.iter().any(|m| m.is(&t.tile.spline_attachments[*i], s.mirror))).collect()
}

impl Editor {
    /// The roads the edits in `built` brought get their road type's rows (see the module's
    /// comment), as part of the step that built them. How many rows.
    pub(crate) fn rows_to_built(&mut self, built: &[(Vec<TileKey>, HashSet<i64>)]) -> usize {
        if built.is_empty() || !self.road_styles.rows.values().any(|r| !r.rows.is_empty()) {
            return 0;
        }
        let Some(doc) = self.doc.as_mut() else { return 0 };
        // the splines brought, and those of them of a type with rows
        let mut new: HashSet<i64> = HashSet::new();
        let mut wanting: Vec<(TileKey, i64, String)> = Vec::new();
        for (tiles, before) in built {
            for k in tiles {
                let Some(t) = doc.tiles.get(k) else { continue };
                for s in t.tile.splines.iter().filter(|s| !s.deleted && !before.contains(&s.id)) {
                    if new.insert(s.id) && self.road_styles.rows(&s.file).is_some_and(|r| !r.rows.is_empty()) {
                        wanting.push((*k, s.id, s.file.to_lowercase()));
                    }
                }
            }
        }
        if wanting.is_empty() {
            return 0;
        }
        let mut by_type: HashMap<String, Vec<Sel>> = HashMap::new();
        for (k, id, file) in wanting {
            let marks = self.road_styles.rows(&file).map(TypeRows::marks).unwrap_or_default();
            // (it has them already: a copy of a road that had them)
            if !type_rows_on(doc, k, id, &marks).is_empty() {
                continue;
            }
            // (it goes on from a road of its type that was there: one without rows stays
            // alike, and one whose rows run on over it was cut in two)
            let s = doc.spline(k, id).unwrap();
            let skip = [(s.prev_id, true), (s.next_id, false)].into_iter().filter(|(l, _)| *l != 0 && !new.contains(l)).any(|(l, before)| {
                let Some((lk, o)) = doc.find_spline(l) else { return false };
                if !o.file.eq_ignore_ascii_case(&file) {
                    return false;
                }
                let on = type_rows_on(doc, lk, l, &marks);
                let end = crate::place::chain_offset_of(doc, o) + o.length;
                on.is_empty() || (before && on.iter().any(|i| doc.tiles[&lk].tile.spline_attachments[*i].offset[2] + doc.tiles[&lk].tile.spline_attachments[*i].range > end + 0.01))
            });
            if !skip {
                by_type.entry(file).or_default().push(Sel::Spline(k, id));
            }
        }
        let mut n = 0;
        for (file, sels) in by_type {
            let Some(r) = self.road_styles.rows(&file).cloned() else { continue };
            let chains = crate::rows::chains(doc, &sels);
            let planned: Vec<_> = chains.iter().flat_map(|c| plan(doc, c, &r.rows)).collect();
            let tiles: HashSet<TileKey> = chains.iter().flatten().map(|s| s.key).collect();
            n += lay(doc, &chains, planned).0;
            for k in tiles {
                self.history.changed_after(k);
            }
        }
        if n > 0 {
            log::info!("rows of objects of their road type on the roads built: {n}");
        }
        n
    }

    /// The road type's rows laid anew on every road of it on the map, in one step of the
    /// history: the rows it laid before taken off, those put on by hand left. How many rows
    /// and objects were laid.
    pub fn type_rows_to_all(&mut self, rel: &str) -> (usize, usize) {
        let Some(r) = self.road_styles.rows(rel).cloned() else { return (0, 0) };
        let Some(doc) = self.doc.as_mut() else { return (0, 0) };
        let sels: Vec<Sel> = doc.tiles.iter().flat_map(|(k, t)| t.tile.splines.iter().filter(|s| !s.deleted && s.file.eq_ignore_ascii_case(rel)).map(|s| Sel::Spline(*k, s.id))).collect();
        if sels.is_empty() {
            return (0, 0);
        }
        self.history.begin(tr("Rows of objects of a road type", "Ряды объектов типа дороги"));
        let tiles: HashSet<TileKey> = sels.iter().filter_map(|s| if let Sel::Spline(k, _) = s { Some(*k) } else { None }).collect();
        for k in &tiles {
            self.history.touch_tile(doc, *k);
        }
        self.history.touch_global(doc);
        let marks = r.marks();
        for s in &sels {
            if let Sel::Spline(k, id) = s {
                for i in type_rows_on(doc, *k, *id, &marks).into_iter().rev() {
                    crate::rows::remove(doc, *k, i);
                }
            }
        }
        let chains = crate::rows::chains(doc, &sels);
        let planned: Vec<_> = chains.iter().flat_map(|c| plan(doc, c, &r.rows)).collect();
        let laid = lay(doc, &chains, planned);
        self.history.commit();
        laid
    }
}

/// A file's path as the maps name it (`Splines\...`), when it lies in the content folder.
fn rel_in_content(roots: &crate::install::Roots, path: &Path) -> Option<String> {
    let canon = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    canon(path).strip_prefix(canon(&roots.content)).ok().map(|s| s.to_string_lossy().replace('/', "\\"))
}

/// The car park object rows of parking lanes are laid with: one of the catalogue's car parks,
/// the base game's own first.
pub fn car_park(lib: &crate::library::Library) -> Option<String> {
    let parks: Vec<&crate::library::Asset> = lib.assets.iter().filter(|a| a.is_car_park).collect();
    parks.iter().find(|a| a.rel.to_lowercase().contains("car_park") || a.rel.to_lowercase().contains("parkplatz")).or(parks.first()).map(|a| a.rel.clone())
}

/// A spline saved by the spline editor at `path`: if it is a road type of the content folder,
/// its rows follow it (the car parks of its parking lanes, rows put beside a lane or an edge
/// moved with it), the bus bays made from it from now on are made from it as it is, and what
/// is to be said about the map: rows changed, junctions made from its old shape.
pub fn after_save(ed: &mut Editor, lib: &crate::library::Library, roots: &crate::install::Roots, path: &Path) -> Option<String> {
    let rel = rel_in_content(roots, path)?;
    let s = Sli::from_bytes(&std::fs::read(path).ok()?);
    ed.forget_bay_types(&rel);
    let mut r = ed.road_styles.rows(&rel).cloned().unwrap_or_default();
    let mut changed = r.refresh(&Section::of(&s));
    let lanes = parking_lanes(&s);
    let park = car_park(lib);
    changed |= r.sync_parking(&lanes, park.as_deref());
    let mut said: Vec<String> = Vec::new();
    if changed {
        ed.road_styles.set_rows(&rel, r);
        ed.history.watch_built = ed.road_styles.wants_built();
        if let Err(e) = ed.road_styles.save(&roots.content) {
            log::warn!("road styles: {e}");
        }
        said.push(tr("its rows of objects changed: lay them on all roads of this type in the Road types window", "его ряды объектов изменились: уложите их на все дороги этого типа в окне «Типы дорог»").to_string());
    }
    if park.is_none() && !lanes.is_empty() {
        said.push(tr("no car park object in the catalogue for its parking lanes", "в каталоге нет объекта парковки для его парковочных полос").to_string());
    }
    let n = ed.junctions_of_type(&rel).len();
    if n > 0 {
        said.push(format!("{} {n}", tr("junctions on the map made from its old shape (Road types: Rebuild junctions of this type):", "перекрёстков на карте сделаны по его старой форме («Типы дорог»: «Перестроить перекрёстки этого типа»):")));
    }
    (!said.is_empty()).then(|| said.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::tests::flat_map;
    use omsi_map::MapSpline;

    const AVENUE: &str = "Splines\\openMapper\\Avenue.sli";

    fn tree_row() -> TypeRow {
        TypeRow { object: "Sceneryobjects\\Trees\\lime.sco".into(), anchor: Anchor::Path(0), offset: 1.0, x: 6.0, step: 10.0, margin: 5.0, both: true, ..Default::default() }
    }

    /// A map with a road of the avenue type north from (100, 0), 60 m long; the editor on it,
    /// its type with a row of trees each side.
    fn editor_with_road() -> Editor {
        let mut doc = flat_map(1);
        doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.push(MapSpline { file: AVENUE.into(), id: 1, pos: [100.0, 0.0, 0.0], length: 60.0, ..Default::default() });
        let mut ed = Editor::default();
        ed.open(doc);
        ed.road_styles.set_rows(AVENUE, TypeRows { rows: vec![tree_row()], retired: Vec::new() });
        // (the frame before the edits: the history starts telling what is built)
        ed.rules_to_built(&mut |_| None);
        ed
    }

    fn rows_of(ed: &Editor, id: i64) -> Vec<SplineAttachment> {
        let doc = ed.doc.as_ref().unwrap();
        let (k, _) = doc.find_spline(id).unwrap();
        crate::rows::rows_on(doc, k, id).into_iter().map(|i| doc.tiles[&k].tile.spline_attachments[i].clone()).collect()
    }

    #[test]
    fn a_road_built_of_the_type_gets_its_rows_and_one_undo_takes_them_back() {
        let mut ed = editor_with_road();
        ed.set_selection(vec![Sel::Spline((0, 0), 1)]);
        ed.parallel_copy(20.0);
        ed.rules_to_built(&mut |_| None);
        let copy = match ed.selection()[0] {
            Sel::Spline(_, id) => id,
            _ => unreachable!(),
        };
        let rows = rows_of(&ed, copy);
        // a row each side, 6 m out, every 10 m from 5 to 55
        assert_eq!(rows.len(), 2, "{rows:?}");
        let mut across: Vec<f64> = rows.iter().map(|a| a.offset[0]).collect();
        across.sort_by(f64::total_cmp);
        assert_eq!(across, vec![-6.0, 6.0]);
        assert!(rows.iter().all(|a| a.interval == 10.0 && (a.range - 50.0).abs() < 1e-6 && a.file.ends_with("lime.sco")));
        // the road it was copied from was not built
        assert!(rows_of(&ed, 1).is_empty());
        // nothing more the next frame
        assert_eq!({ let b = ed.history.take_built(); ed.rows_to_built(&b) }, 0);
        ed.undo();
        assert!(ed.doc.as_ref().unwrap().find_spline(copy).is_none());
        ed.redo();
        assert_eq!(rows_of(&ed, copy).len(), 2, "the redo brings the rows back");
    }

    #[test]
    fn a_mirrored_road_has_its_rows_on_the_other_side() {
        let mut ed = editor_with_road();
        let mut r = ed.road_styles.rows(AVENUE).cloned().unwrap();
        r.rows[0].both = false;
        ed.road_styles.set_rows(AVENUE, r);
        ed.doc.as_mut().unwrap().tiles.get_mut(&(0, 0)).unwrap().tile.splines[0].mirror = true;
        ed.set_selection(vec![Sel::Spline((0, 0), 1)]);
        ed.parallel_copy(20.0);
        ed.rules_to_built(&mut |_| None);
        let copy = match ed.selection()[0] {
            Sel::Spline(_, id) => id,
            _ => unreachable!(),
        };
        let rows = rows_of(&ed, copy);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].offset[0], -6.0, "the lane's side of a mirrored road");
        assert_eq!(rows[0].rot[0], 180.0);
    }

    #[test]
    fn a_road_cut_in_two_keeps_its_row_once() {
        let mut ed = editor_with_road();
        assert_eq!(ed.type_rows_to_all(AVENUE), (2, 12));
        ed.rules_to_built(&mut |_| None);
        ed.cut_spline((0, 0), 1, 30.0);
        assert_eq!({ let b = ed.history.take_built(); ed.rows_to_built(&b) }, 0, "the rows of the first half run on over the second");
        // and a road without rows cut in two stays alike
        let mut ed = editor_with_road();
        ed.cut_spline((0, 0), 1, 30.0);
        assert_eq!({ let b = ed.history.take_built(); ed.rows_to_built(&b) }, 0);
    }

    #[test]
    fn apply_to_all_lays_them_anew_and_leaves_rows_put_on_by_hand() {
        let mut ed = editor_with_road();
        let t = ed.doc.as_mut().unwrap().tiles.get_mut(&(0, 0)).unwrap();
        t.tile.splines.push(MapSpline { file: AVENUE.to_lowercase(), id: 2, pos: [300.0, 0.0, 0.0], length: 40.0, mirror: true, ..Default::default() });
        t.tile.splines.push(MapSpline { file: "Splines\\other.sli".into(), id: 3, pos: [500.0, 0.0, 0.0], length: 40.0, ..Default::default() });
        // (a lamp put on by hand)
        t.tile.spline_attachments.push(SplineAttachment { file: "lamp.sco".into(), id: 90, spline_index: 0, offset: [8.0, 0.0, 2.0], interval: 20.0, range: 40.0, ..Default::default() });
        // 60 m: 6 each side; 40 m: 4 each side
        assert_eq!(ed.type_rows_to_all(AVENUE), (4, 20));
        assert_eq!(rows_of(&ed, 1).len(), 3);
        assert!(rows_of(&ed, 3).is_empty());
        // changed: one side only, 2 m further out; laid again, the old rows go
        let mut r = ed.road_styles.rows(AVENUE).cloned().unwrap();
        let old = r.rows[0].clone();
        r.rows[0].both = false;
        r.rows[0].offset = 3.0;
        r.rows[0].x = 8.5;
        r.retire(&old);
        ed.road_styles.set_rows(AVENUE, r);
        assert_eq!(ed.type_rows_to_all(AVENUE), (2, 10));
        let on1 = rows_of(&ed, 1);
        assert_eq!(on1.len(), 2, "the new row and the lamp: {on1:?}");
        assert!(on1.iter().any(|a| a.file == "lamp.sco") && on1.iter().any(|a| a.offset[0] == 8.5));
        assert_eq!(rows_of(&ed, 2).iter().map(|a| a.offset[0]).collect::<Vec<_>>(), vec![-8.5], "mirrored");
        // one undo step back to the first rows
        ed.undo();
        assert_eq!(rows_of(&ed, 1).len(), 3);
        // a type without rows any more: laid anew, its rows go
        let mut r = ed.road_styles.rows(AVENUE).cloned().unwrap();
        let old = r.rows.remove(0);
        r.retire(&old);
        ed.road_styles.set_rows(AVENUE, r);
        assert_eq!(ed.type_rows_to_all(AVENUE), (0, 0));
        assert_eq!(rows_of(&ed, 1).len(), 1);
        assert!(rows_of(&ed, 2).is_empty());
    }

    #[test]
    fn rows_are_put_beside_lanes_and_edges_and_parking_lanes_get_car_parks() {
        let sec = Section { paths: vec![-5.0, -1.75, 1.75, 5.0], kinds: vec![1, 0, 0, 1], left: -6.5, right: 6.5 };
        let mut r = TypeRows { rows: vec![tree_row(), TypeRow { object: "lamp.sco".into(), anchor: Anchor::Right, offset: -0.5, x: 6.0, ..Default::default() }], retired: Vec::new() };
        assert!(r.refresh(&sec));
        assert_eq!(r.rows[0].x, -4.0);
        assert_eq!(r.rows[1].x, 6.0);
        assert!(!r.refresh(&sec));
        // the old place is kept, to be taken off the roads
        assert!(r.retired.iter().any(|m| m.x == 6.0 && m.object.ends_with("lime.sco")));
        // a lane number the type does not have: it stays where it was
        r.rows[0].anchor = Anchor::Path(9);
        assert!(!r.refresh(&sec));
        // parking lanes: a row of car parks each, the left one facing against the spline
        assert!(r.sync_parking(&[(4.6, 0.1, 0), (-4.6, 0.1, 1)], Some("Sceneryobjects\\Generic\\car_park.sco")));
        let parks: Vec<&TypeRow> = r.rows.iter().filter(|x| x.parking).collect();
        assert_eq!(parks.len(), 2);
        assert!(parks.iter().all(|p| p.step == PARKING_STEP && p.tilt && p.height == 0.1));
        assert_eq!(parks.iter().find(|p| p.x < 0.0).unwrap().turn, 180.0);
        assert!(!r.sync_parking(&[(4.6, 0.1, 0), (-4.6, 0.1, 1)], Some("x.sco")), "they have their rows");
        // one parking lane gone: its row too, kept as retired
        assert!(r.sync_parking(&[(4.6, 0.1, 0)], None));
        assert_eq!(r.rows.iter().filter(|x| x.parking).count(), 1);
        assert!(r.retired.iter().any(|m| m.x == -4.6));
    }

    #[test]
    fn rows_keep_in_the_road_styles_and_old_files_load() {
        let dir = std::env::temp_dir().join(format!("om-type-rows-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("openMapper")).unwrap();
        // a file of before the rows: styles, pieces and rules
        std::fs::write(dir.join("openMapper/road_styles.json"), "{\"styles\": {}, \"pieces\": {}, \"rules\": {\"splines\\\\a.sli\": {\"all\": {\"speed\": 30.0}}}}").unwrap();
        let mut st = crate::road_maker::Styles::load(&dir);
        assert!(st.rules("Splines\\A.sli").is_some() && st.rows.is_empty() && !st.rows.values().any(|r| !r.rows.is_empty()));
        st.set_rows(AVENUE, TypeRows { rows: vec![tree_row()], retired: Vec::new() });
        st.set_rows("Splines\\B.sli", TypeRows::default());
        assert!(st.wants_built());
        st.save(&dir).unwrap();
        let back = crate::road_maker::Styles::load(&dir);
        assert_eq!(back.rows(&AVENUE.to_uppercase()).map(|r| r.rows.clone()), Some(vec![tree_row()]));
        assert_eq!(back.rows.len(), 1, "a type without rows is not kept");
        let _ = std::fs::remove_dir_all(dir);
    }
}
