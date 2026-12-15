//! The car parks openOMSI's cars cannot use, for the map check. A car park (`[carpark_p]`)
//! gets a car of the map's parking list when its tile is loaded, and the traffic finds out
//! which lane it stands beside: openOMSI takes the nearest street lane, either way, and a
//! car only parks in the space (and pulls out of it again) when the space lies 1.2 to 4.2 m
//! to the right of that lane, in line with it within 12°, at least 8 m after the lane's start
//! and 4 m before its end, and the lane is open to cars (`omsi-app/src/traffic/parked.rs`).
//! A space with no lane near stands for good: fine in a car park of its own, off the street.
//! A lane is one road piece's `[path]` (openOMSI does not run them together), so a space by a
//! joint of two pieces is at a lane's end.
//!
//! Which list a car park takes is its first string as a number: none or 0 is
//! `parklist_p.txt`, n is `parklist_p_n.txt`; a list that is empty or missing leaves the
//! car parks empty.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

use glam::{DVec2, DVec3, Vec3};
use omsi_geometry::SplineCurve;
use omsi_map::{MapRule, MapSpline};

use crate::check::{Fix, Issue, Kind, Severity};
use crate::doc::{tile_origin, Document, Sel, TileKey};
use crate::history::History;
use crate::i18n::tr;
use crate::library::Library;
use crate::roads;

/// The space beside its lane a car parks in (m to the right of the lane's middle).
pub const SIDE: std::ops::Range<f64> = 1.2..4.2;
/// How far a space may turn from its lane (degrees).
pub const TURN: f64 = 12.0;
/// How much lane a car needs before the space to slow down and pull in, and after it (m).
pub const BEFORE: f64 = 8.0;
pub const AFTER: f64 = 4.0;
/// Farther from any lane than this a space is no space at the kerb but one of a car park
/// of its own (m).
pub const ROADSIDE: f64 = 8.0;
/// Where the fix puts a space: beside the lane as the Logic tool puts car parks (m).
pub const KERB: f64 = 2.6;

/// Why openOMSI's cars cannot use a space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    /// No street lane beside it: the car stands there for good.
    NoLane,
    /// In the lane itself, or half in it.
    InLane,
    /// On the other side of its lane (the left where traffic keeps right).
    WrongSide,
    /// Beside the lane, but too far out.
    TooFar,
    /// Facing against the traffic of its lane.
    Against,
    /// Turned away from its lane (across the kerb, or a little askew).
    Askew,
    /// Where its lane starts or ends.
    LaneEnd,
    /// Beside a lane cars keep off (`[rule] no_cars`: a bus lane).
    NoCars,
}

/// The verdict on one space, and its lane where there is one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Verdict {
    pub fault: Option<Fault>,
    /// To the right of the lane (m; to the left where traffic keeps left).
    pub side: f64,
    /// How far it turns from the lane (degrees, -180..180).
    pub turn: f64,
    /// Where along the lane, and the lane's length (m).
    pub along: f64,
    pub length: f64,
    /// The lane's middle there and its heading.
    pub foot: DVec2,
    pub heading: f64,
}

impl Verdict {
    fn none() -> Verdict {
        Verdict { fault: Some(Fault::NoLane), side: 0.0, turn: 0.0, along: 0.0, length: 0.0, foot: DVec2::ZERO, heading: 0.0 }
    }

    /// Where the fix puts the space and which way it turns it, when one click puts it right.
    pub fn fix(&self, left_hand: bool) -> Option<(DVec2, f64)> {
        let kerb = roads::right(self.heading) * if left_hand { -1.0 } else { 1.0 };
        match self.fault? {
            // (at the kerb beside where it stands, in line with the lane)
            Fault::InLane | Fault::WrongSide | Fault::TooFar => Some((self.foot + kerb * KERB, self.heading)),
            Fault::Against => Some((self.foot + kerb * self.side, self.heading)),
            // (a space across the kerb is one of a row of bays: left as it is)
            Fault::Askew if self.turn.abs() < 45.0 => Some((self.foot + kerb * self.side, self.heading)),
            _ => None,
        }
    }
}

/// One way along a street lane (world, the way traffic drives it).
#[derive(Debug, Clone)]
pub struct CarLane {
    pub pts: Vec<DVec2>,
    /// Distance along at each point.
    pub along: Vec<f64>,
    pub no_cars: bool,
}

impl CarLane {
    pub fn new(pts: Vec<DVec2>, no_cars: bool) -> CarLane {
        let mut along = Vec::with_capacity(pts.len());
        let mut acc = 0.0;
        for (i, p) in pts.iter().enumerate() {
            if i > 0 {
                acc += (*p - pts[i - 1]).length();
            }
            along.push(acc);
        }
        CarLane { pts, along, no_cars }
    }

    fn length(&self) -> f64 {
        *self.along.last().unwrap_or(&0.0)
    }

    /// The point nearest `p`: (distance off, along, foot, heading there).
    fn nearest(&self, p: DVec2) -> Option<(f64, f64, DVec2, f64)> {
        let mut best: Option<(f64, f64, DVec2, f64)> = None;
        for (i, w) in self.pts.windows(2).enumerate() {
            let ab = w[1] - w[0];
            let len2 = ab.length_squared();
            if len2 < 1e-9 {
                continue;
            }
            let t = ((p - w[0]).dot(ab) / len2).clamp(0.0, 1.0);
            let q = w[0] + ab * t;
            let d = (p - q).length();
            if best.map(|b| d < b.0).unwrap_or(true) {
                best = Some((d, self.along[i] + (self.along[i + 1] - self.along[i]) * t, q, roads::heading_of(ab)));
            }
        }
        best
    }
}

/// How a space stands to one lane (the faults in the order the game tries them).
fn against(lane: &CarLane, at: DVec2, heading: f64, left_hand: bool) -> Option<Verdict> {
    let (_, along, foot, h) = lane.nearest(at)?;
    let side = (at - foot).dot(roads::right(h)) * if left_hand { -1.0 } else { 1.0 };
    let turn = roads::signed_deg(heading - h);
    let length = lane.length();
    let fault = if side < SIDE.start {
        // (a car's half width: further over it stands clear of the lane, on its other side)
        Some(if side > -SIDE.start { Fault::InLane } else { Fault::WrongSide })
    } else if side >= SIDE.end {
        Some(Fault::TooFar)
    } else if turn.abs() > 150.0 {
        Some(Fault::Against)
    } else if turn.abs() > TURN {
        Some(Fault::Askew)
    } else if along < BEFORE || along > length - AFTER {
        Some(Fault::LaneEnd)
    } else if lane.no_cars {
        Some(Fault::NoCars)
    } else {
        None
    };
    Some(Verdict { fault, side, turn, along, length, foot, heading: h })
}

/// The verdict on a space at `at` facing `heading` among the lanes near it: the nearest lane
/// decides, and of a road's two ways (they lie on one line) the one that suits the space.
pub fn judge<'a>(at: DVec2, heading: f64, lanes: impl IntoIterator<Item = &'a CarLane>, left_hand: bool) -> Verdict {
    let mut near: Vec<(f64, &CarLane)> = lanes.into_iter().filter_map(|l| l.nearest(at).map(|n| (n.0, l))).collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(&(best, _)) = near.first() else { return Verdict::none() };
    if best > ROADSIDE {
        return Verdict::none();
    }
    // (of lanes as near, the one it is right for, else the one it stands on the kerb side of)
    let worse = |v: &Verdict| match v.fault {
        None => 0,
        Some(Fault::WrongSide) => 2,
        Some(_) => 1,
    };
    near.iter().take_while(|n| n.0 <= best + 0.05).filter_map(|n| against(n.1, at, heading, left_hand)).min_by_key(worse).unwrap_or_else(Verdict::none)
}

/// One car park of the map.
#[derive(Debug, Clone)]
pub struct Space {
    pub sel: Sel,
    pub at: DVec2,
    pub heading: f64,
    /// Which parking list it takes (0: `parklist_p.txt`).
    pub list: usize,
    /// A plain object (a row's copies cannot be moved one by one).
    pub own: bool,
}

/// What the parking check needs of the map (copied, for the check's thread).
#[derive(Default)]
pub struct Input {
    pub spaces: Vec<Space>,
    /// Splines whose files have paths: (file, the spline, its tile's origin).
    roads: Vec<(String, MapSpline, DVec2)>,
    /// Objects with paths of their own (junctions, crossings): (file, where, turned, rules).
    objects: Vec<(String, DVec2, [f64; 3], Vec<MapRule>)>,
    pub left_hand: bool,
    /// The map's `parklist_p.txt`.
    pub parked: Vec<String>,
    pub map_dir: PathBuf,
}

/// Which parking list a car park takes: its first string as a number (Omsi.exe reads it
/// with `StrToInt`: 0 when it is none).
pub fn list_of(strings: &[String]) -> usize {
    strings.first().and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(0)
}

/// The heading a pose faces (its forward axis, clockwise from north).
fn heading_of_pose(p: &crate::place::Pose) -> f64 {
    let f = p.rot.transform_vector3(Vec3::Y);
    roads::norm_deg((f.x as f64).atan2(f.y as f64).to_degrees())
}

pub fn input(doc: &Document, lib: &Library) -> Input {
    let mut out = Input { left_hand: doc.global.left_hand_traffic, parked: doc.traffic.parked.clone(), map_dir: doc.source.clone().unwrap_or_else(|| doc.dir.clone()), ..Default::default() };
    let park = |file: &str| lib.find(file).map(|a| a.is_car_park).unwrap_or(false);
    let rows = crate::place::row_index(doc);
    for (k, t) in &doc.tiles {
        let org = tile_origin(*k);
        for o in t.tile.objects.iter().filter(|o| park(&o.file)) {
            out.spaces.push(Space { sel: Sel::Object(*k, o.id), at: org + DVec2::new(o.pos[0], o.pos[1]), heading: o.rot[0], list: list_of(&o.extra), own: true });
        }
        for a in t.tile.spline_attachments.iter().filter(|a| park(&a.file)) {
            for c in crate::place::row_objects(a, &t.tile.splines, org, &rows) {
                out.spaces.push(Space { sel: Sel::Attached(*k, a.id), at: c.pose.pos.truncate(), heading: heading_of_pose(&c.pose), list: list_of(&a.strings), own: false });
            }
        }
    }
    if out.spaces.is_empty() {
        return out;
    }
    for (k, t) in &doc.tiles {
        let org = tile_origin(*k);
        for s in t.tile.splines.iter().filter(|s| !s.deleted) {
            if lib.find(&s.file).map(|a| a.lanes.0 > 0).unwrap_or(false) {
                out.roads.push((s.file.clone(), s.clone(), org));
            }
        }
        for o in t.tile.objects.iter().filter(|o| lib.find(&o.file).map(|a| a.paths > 0).unwrap_or(false)) {
            out.objects.push((o.file.clone(), org + DVec2::new(o.pos[0], o.pos[1]), o.rot, o.rules.clone()));
        }
    }
    out
}

fn no_cars(rules: &[MapRule], path: usize) -> bool {
    rules.iter().any(|r| !r.kill && r.path_index == path as i32 && r.kind.eq_ignore_ascii_case("no_cars"))
}

/// Both ways of a path the traffic may drive (`direction` 0 along, 1 against, 2 both).
fn ways(pts: Vec<DVec2>, direction: i32, no_cars: bool, out: &mut Vec<CarLane>) {
    if pts.len() < 2 {
        return;
    }
    if direction != 1 {
        out.push(CarLane::new(pts.clone(), no_cars));
    }
    if direction != 0 {
        out.push(CarLane::new(pts.into_iter().rev().collect(), no_cars));
    }
}

/// The street lanes of the roads and objects (their files read from the roots).
fn lanes(input: &Input, roots: &[PathBuf]) -> Vec<CarLane> {
    let mut files = crate::timetable::network::Files::new(roots.to_vec());
    let mut out = Vec::new();
    for (file, s, org) in &input.roads {
        let Some(info) = files.get(file) else { continue };
        let c = SplineCurve::from_map(s, *org);
        let n = (s.length / 3.0).ceil().clamp(1.0, 400.0) as usize;
        let mirror = if s.mirror { -1.0 } else { 1.0 };
        for (pi, p) in info.paths.iter().enumerate().filter(|(_, p)| p.kind == 0) {
            let x = p.start[0] as f64 * mirror;
            let pts = (0..=n).map(|i| c.offset_point(s.length * i as f64 / n as f64, x, 0.0).truncate()).collect();
            // (a mirrored spline's lanes run the other way)
            let dir = match (p.direction, s.mirror) {
                (0, true) => 1,
                (1, true) => 0,
                (d, _) => d,
            };
            ways(pts, dir, no_cars(&s.rules, pi), &mut out);
        }
    }
    for (file, at, rot, rules) in &input.objects {
        let Some(info) = files.get(file) else { continue };
        let pose = crate::place::Pose::of_object(DVec3::new(at.x, at.y, 0.0), *rot);
        for (pi, p) in info.paths.iter().enumerate().filter(|(_, p)| p.kind == 0) {
            let c = crate::lanes::object_path_curve(p);
            if !(c.length > 0.05 && c.length < 5000.0) {
                continue;
            }
            let n = (c.length / 2.0).ceil().clamp(1.0, 200.0) as usize;
            let pts = (0..=n).map(|i| crate::object_paths::world_point(&c, c.length * i as f64 / n as f64, &pose, None).truncate()).collect();
            ways(pts, p.direction, no_cars(rules, pi), &mut out);
        }
    }
    out
}

/// The parking lists of the stock maps of the installation, the first one there is (only
/// the cars that are installed).
pub fn stock_list(roots: &[PathBuf]) -> Vec<String> {
    let Some(omsi) = roots.last() else { return Vec::new() };
    for m in ["Grundorf", "Berlin-Spandau"] {
        let list: Vec<String> = omsi_map::ailists::load_list(&omsi.join("maps").join(m).join("parklist_p.txt")).into_iter().filter(|c| roots.iter().any(|r| omsi_cfg::vfs::is_file(&omsi_cfg::resolve_path(r, c)))).collect();
        if !list.is_empty() {
            return list;
        }
    }
    Vec::new()
}

/// The faults of a space, for the list: what it is and the figure that shows it.
fn detail(v: &Verdict) -> String {
    match v.fault {
        Some(Fault::NoLane) | None => tr("no lane beside it: the car stays put", "рядом нет полосы: машина стоит на месте").to_string(),
        Some(Fault::InLane) => format!("{} ({:.1} m)", tr("in the lane", "на полосе"), v.side),
        Some(Fault::WrongSide) => format!("{} ({:.1} m)", tr("on the wrong side of the lane", "не с той стороны полосы"), v.side),
        Some(Fault::TooFar) => format!("{:.1} m {}", v.side, tr("from the lane", "от полосы")),
        Some(Fault::Against) => tr("facing against the traffic", "стоит против движения").to_string(),
        Some(Fault::Askew) => format!("{:+.0}° {}", v.turn, tr("to the lane", "к полосе")),
        Some(Fault::LaneEnd) => format!("{} ({:.0} / {:.0} m)", tr("at a lane's end", "у конца полосы"), v.along, v.length),
        Some(Fault::NoCars) => tr("beside a lane closed to cars", "у полосы, закрытой для машин").to_string(),
    }
}

/// How many issues of the parking check are listed (the rest are counted).
const LIST: usize = 300;

/// The parking issues of the map.
pub fn issues(input: &Input, roots: &[PathBuf], out: &mut Vec<Issue>) {
    if input.spaces.is_empty() {
        return;
    }
    let lanes = lanes(input, roots);
    // (the lanes' points on a grid: a space looks at the lanes of the cells round it)
    let cell = 25.0;
    let key = |p: DVec2| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), BTreeSet<usize>> = HashMap::new();
    for (i, l) in lanes.iter().enumerate() {
        for w in l.pts.windows(2) {
            // (every cell a segment passes: a lane's points lie 3 m apart, a cell 25 m)
            grid.entry(key(w[0])).or_default().insert(i);
            grid.entry(key(w[1])).or_default().insert(i);
        }
    }
    let near = |p: DVec2| {
        let (x, y) = key(p);
        let mut v = BTreeSet::new();
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(s) = grid.get(&(x.saturating_add(dx), y.saturating_add(dy))) {
                    v.extend(s.iter().copied());
                }
            }
        }
        v
    };
    // (a row's copies are one issue: the first that cannot be used, and how many)
    let mut rows: HashMap<Sel, (usize, usize, Verdict, DVec2)> = HashMap::new();
    let mut listed = 0;
    for s in &input.spaces {
        let v = judge(s.at, s.heading, near(s.at).into_iter().map(|i| &lanes[i]), input.left_hand);
        let Some(fault) = v.fault else {
            if !s.own {
                rows.entry(s.sel).or_insert((0, 0, v, s.at)).1 += 1;
            }
            continue;
        };
        if !s.own {
            let e = rows.entry(s.sel).or_insert((0, 0, v, s.at));
            if e.0 == 0 {
                e.2 = v;
                e.3 = s.at;
            }
            e.0 += 1;
            e.1 += 1;
            continue;
        }
        listed += 1;
        if listed > LIST {
            continue;
        }
        let fix = v.fix(input.left_hand).and_then(|(to, h)| match s.sel {
            Sel::Object(k, id) => Some(Fix::ParkSpace(k, id, [to.x, to.y], h)),
            _ => None,
        });
        out.push(Issue { severity: severity(fault), kind: Kind::ParkingSpace, title: format!("{} {}", tr("car park", "парковка"), sel_id(s.sel)), detail: detail(&v), at: Some(s.at), sel: Some(s.sel), fix });
    }
    let mut rows: Vec<_> = rows.into_iter().filter(|r| r.1 .0 > 0).collect();
    rows.sort_by_key(|r| sel_id(r.0));
    for (sel, (bad, all, v, at)) in rows {
        let fault = v.fault.unwrap_or(Fault::NoLane);
        out.push(Issue { severity: severity(fault), kind: Kind::ParkingSpace, title: format!("{} {} ({bad} / {all})", tr("row of car parks", "ряд парковок"), sel_id(sel)), detail: detail(&v), at: Some(at), sel: Some(sel), fix: None });
    }
    list_issues(input, roots, out);
}

fn severity(f: Fault) -> Severity {
    match f {
        Fault::InLane | Fault::WrongSide | Fault::TooFar | Fault::Against => Severity::Warning,
        _ => Severity::Info,
    }
}

fn sel_id(s: Sel) -> i64 {
    match s {
        Sel::Object(_, id) | Sel::Attached(_, id) | Sel::Spline(_, id) => id,
    }
}

/// The parking lists the car parks take: missing or empty ones, and cars they name that are
/// not installed.
fn list_issues(input: &Input, roots: &[PathBuf], out: &mut Vec<Issue>) {
    let mut lists: Vec<usize> = input.spaces.iter().map(|s| s.list).collect();
    lists.sort();
    lists.dedup();
    for n in lists {
        let first = input.spaces.iter().find(|s| s.list == n).unwrap();
        let count = input.spaces.iter().filter(|s| s.list == n).count();
        let name = if n == 0 { "parklist_p.txt".to_string() } else { format!("parklist_p_{n}.txt") };
        let cars = if n == 0 { input.parked.clone() } else { omsi_map::ailists::load_list(&omsi_cfg::resolve_path(&input.map_dir, &name)) };
        if cars.is_empty() {
            // (the stock maps' list, where the installation has one)
            let fix = (n == 0 && !stock_list(roots).is_empty()).then(|| Fix::StockParked(roots.to_vec()));
            out.push(Issue { severity: Severity::Warning, kind: Kind::ParkingList, title: name, detail: format!("{count} {}", tr("car parks stay empty", "парковок останутся пустыми")), at: Some(first.at), sel: Some(first.sel), fix });
            continue;
        }
        for car in cars.iter().filter(|c| !roots.is_empty() && !roots.iter().any(|r| omsi_cfg::vfs::is_file(&omsi_cfg::resolve_path(r, c)))) {
            out.push(Issue { severity: Severity::Warning, kind: Kind::ParkingList, title: car.clone(), detail: format!("{} {name}", tr("not installed, in", "не установлена, в")), at: None, sel: None, fix: None });
        }
    }
}

/// Put a car park where the fix says, turned the way it says (inside a step the caller has
/// open). Whether it moved: not when it is gone or would leave its tile.
pub fn put(doc: &mut Document, hist: &mut History, k: TileKey, id: i64, to: DVec2, heading: f64) -> bool {
    if doc.object(k, id).is_none() || crate::doc::tile_of(to) != k {
        return false;
    }
    hist.touch_tile(doc, k);
    let org = tile_origin(k);
    if let Some(o) = doc.object_mut(k, id) {
        o.pos[0] = to.x - org.x;
        o.pos[1] = to.y - org.y;
        o.rot[0] = roads::norm_deg(heading);
    }
    doc.tiles.get_mut(&k).map(|t| t.touch_content());
    true
}

/// The kinds' names and help in the check's list.
pub fn space_label() -> &'static str {
    tr("Car parks openOMSI's cars cannot use", "Парковки, которыми машины openOMSI не пользуются")
}

pub fn space_help() -> &'static str {
    tr("openOMSI's cars park in a space and pull out of it again only when it lies 1.2 to 4.2 m right of the nearest lane (left where traffic keeps left), faces the way the lane goes (within 12°), lies at least 8 m after the lane's start and 4 m before its end, and the lane is open to cars. Each road piece is a lane of its own, so a space by the joint of two pieces is at a lane's end: move it a few metres along. A car in the lane stands in the traffic's way. A space with no lane beside it keeps its car for good, which is fine in a car park off the street. \"Fix\" turns a space to face the traffic, or moves it to the kerb.", "Машины openOMSI заезжают на место и выезжают с него, только если оно лежит в 1,2–4,2 м справа от ближайшей полосы (слева при левостороннем движении), смотрит по ходу полосы (до 12°), не ближе 8 м от начала полосы и 4 м от её конца, а полоса открыта для машин. Каждый участок дороги — своя полоса, так что место у стыка двух участков стоит у конца полосы: сдвиньте его на несколько метров. Машина на полосе мешает движению. Место без полосы рядом держит машину всегда, что нормально для стоянки в стороне от улицы. «Исправить» развернёт место по ходу движения или поставит его к бордюру.")
}

pub fn list_label() -> &'static str {
    tr("Parking lists", "Списки парковки")
}

pub fn list_help() -> &'static str {
    tr("A car park takes a car from the map's parking list (parklist_p.txt, or parklist_p_n.txt for a car park whose first string is n). Without the list, or with an empty one, the car parks stay empty; a car the list names that is not installed is left out. Edit the list in Map > Traffic and AI, or \"Fix\" copies the list of OMSI 2's own maps (the cars that are installed).", "Парковка берёт машину из списка парковки карты (parklist_p.txt или parklist_p_n.txt для парковки с первой строкой n). Без списка или с пустым списком парковки остаются пустыми; машина из списка, которая не установлена, пропускается. Измените список в Карта > Трафик и ИИ или «Исправить» скопирует список карт OMSI 2 (установленные машины).")
}

/// Fill the map's parking list from the stock maps' (inside a step the caller has open).
pub fn fill_stock(doc: &mut Document, hist: &mut History, roots: &[PathBuf]) -> bool {
    if !doc.traffic.parked.is_empty() {
        return false;
    }
    let list = stock_list(roots);
    if list.is_empty() {
        return false;
    }
    let before = doc.traffic.clone();
    doc.traffic.parked = list;
    doc.traffic.touch(crate::traffic::File::Parked);
    hist.push_snapshot(tr("Parking list from OMSI 2's maps", "Список парковки из карт OMSI 2"), crate::history::Snapshot { traffic: Some(before), ..Default::default() });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A straight lane north along x = 0, 100 m long.
    fn north(no_cars: bool) -> CarLane {
        CarLane::new((0..=20).map(|i| DVec2::new(0.0, i as f64 * 5.0)).collect(), no_cars)
    }

    fn fault(at: DVec2, heading: f64, lanes: &[CarLane]) -> Option<Fault> {
        judge(at, heading, lanes, false).fault
    }

    #[test]
    fn a_space_at_the_kerb_in_line_is_used() {
        let l = [north(false)];
        assert_eq!(fault(DVec2::new(2.6, 50.0), 0.0, &l), None);
        assert_eq!(fault(DVec2::new(2.6, 50.0), 10.0, &l), None);
    }

    #[test]
    fn each_fault_is_told() {
        let l = [north(false)];
        assert_eq!(fault(DVec2::new(30.0, 50.0), 0.0, &l), Some(Fault::NoLane));
        assert_eq!(fault(DVec2::new(30.0, 50.0), 0.0, &[]), Some(Fault::NoLane));
        assert_eq!(fault(DVec2::new(0.5, 50.0), 0.0, &l), Some(Fault::InLane));
        assert_eq!(fault(DVec2::new(-2.6, 50.0), 0.0, &l), Some(Fault::WrongSide));
        assert_eq!(fault(DVec2::new(6.0, 50.0), 0.0, &l), Some(Fault::TooFar));
        assert_eq!(fault(DVec2::new(2.6, 50.0), 180.0, &l), Some(Fault::Against));
        assert_eq!(fault(DVec2::new(2.6, 50.0), 25.0, &l), Some(Fault::Askew));
        assert_eq!(fault(DVec2::new(2.6, 50.0), 90.0, &l), Some(Fault::Askew));
        assert_eq!(fault(DVec2::new(2.6, 5.0), 0.0, &l), Some(Fault::LaneEnd));
        assert_eq!(fault(DVec2::new(2.6, 98.0), 0.0, &l), Some(Fault::LaneEnd));
        assert_eq!(fault(DVec2::new(2.6, 50.0), 0.0, &[north(true)]), Some(Fault::NoCars));
    }

    /// A two-way road's two ways lie on one line: a space on either kerb belongs to the way
    /// it stands right of, facing that way.
    #[test]
    fn a_two_way_road_serves_both_kerbs() {
        let fwd = north(false);
        let back = CarLane::new(fwd.pts.iter().rev().copied().collect(), false);
        let l = [fwd, back];
        assert_eq!(fault(DVec2::new(2.6, 50.0), 0.0, &l), None);
        assert_eq!(fault(DVec2::new(-2.6, 50.0), 180.0, &l), None);
        // facing north on the west kerb: against the way going south
        assert_eq!(fault(DVec2::new(-2.6, 50.0), 0.0, &l), Some(Fault::Against));
    }

    /// Where traffic keeps left the kerb is on the left of the lane.
    #[test]
    fn left_hand_traffic_parks_on_the_left() {
        let l = [north(false)];
        assert_eq!(judge(DVec2::new(-2.6, 50.0), 0.0, &l, true).fault, None);
        assert_eq!(judge(DVec2::new(2.6, 50.0), 0.0, &l, true).fault, Some(Fault::WrongSide));
    }

    /// The fix turns a space round where it stands, and moves one in the lane to the kerb.
    #[test]
    fn the_fix_faces_the_traffic_at_the_kerb() {
        let l = [north(false)];
        let v = judge(DVec2::new(3.0, 50.0), 180.0, &l, false);
        let (to, h) = v.fix(false).unwrap();
        assert!((to - DVec2::new(3.0, 50.0)).length() < 1e-6 && h.abs() < 1e-6, "{to} {h}");
        assert_eq!(judge(to, h, &l, false).fault, None);
        let v = judge(DVec2::new(0.3, 50.0), 0.0, &l, false);
        let (to, h) = v.fix(false).unwrap();
        assert!((to - DVec2::new(KERB, 50.0)).length() < 1e-6, "{to}");
        assert_eq!(judge(to, h, &l, false).fault, None);
        // (a bay across the kerb is left alone, and so is a space at a lane's end)
        assert!(judge(DVec2::new(2.6, 50.0), 90.0, &l, false).fix(false).is_none());
        assert!(judge(DVec2::new(2.6, 2.0), 0.0, &l, false).fix(false).is_none());
    }

    #[test]
    fn a_car_park_takes_the_list_its_first_string_names() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(list_of(&s(&[])), 0);
        assert_eq!(list_of(&s(&["2", "x"])), 2);
        assert_eq!(list_of(&s(&[" 1 "])), 1);
        assert_eq!(list_of(&s(&["Taxi"])), 0);
    }

    /// A map with car parks and no parking list is told so; the spaces themselves are judged
    /// against the lanes.
    #[test]
    fn car_parks_without_a_list_are_named() {
        let input = Input { spaces: vec![Space { sel: Sel::Object((0, 0), 7), at: DVec2::new(10.0, 10.0), heading: 0.0, list: 0, own: true }], ..Default::default() };
        let mut out = Vec::new();
        issues(&input, &[], &mut out);
        assert!(out.iter().any(|i| i.kind == Kind::ParkingList && i.title == "parklist_p.txt"), "{out:?}");
        // (no lanes at all: the space keeps its car, a note)
        assert!(out.iter().any(|i| i.kind == Kind::ParkingSpace && i.severity == Severity::Info), "{out:?}");
        let input = Input { parked: vec!["Sceneryobjects\\Parked\\golf.sco".into()], ..input };
        let mut out = Vec::new();
        issues(&input, &[], &mut out);
        assert!(!out.iter().any(|i| i.kind == Kind::ParkingList), "{out:?}");
    }
}
