//! The rail paths for the map check: the tracks as trams and trains run them (every rail
//! `[path]` of the splines and objects, linked by their ends as openOMSI links them:
//! `timetable::network`). A track that ends in the middle of the map with no buffer stop
//! there, a switch whose branch leads nowhere, a switch object whose own data cannot work,
//! and tracks that part ways where no switch object stands to send a train one way or the
//! other.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use glam::{DVec2, DVec3};

use crate::check::{Issue, Kind, Severity};
use crate::doc::{tile_of, tile_origin, tile_size, Document, Sel, TileKey};
use crate::i18n::tr;
use crate::timetable::network::{Files, Network};

/// A track end this near the edge of the map runs on off it (m).
const EDGE: f64 = 30.0;
/// A track end this near a buffer stop is closed by it (m).
const BUFFER: f64 = 20.0;
/// Ends of one piece this near one another are one end (the rails of a double track, the
/// two ways along one rail; m).
const SAME_END: f64 = 6.0;
/// Paths of a switch that meet at its toe lie this near one another (m).
const TOE: f64 = 0.3;

/// What a switch object's file says of its points.
#[derive(Debug, Clone, Default)]
pub struct SwitchFile {
    /// `[switch]`: how many positions the points have.
    pub positions: Option<i32>,
    /// Each `[path]`: its kind (2 a track), the `[switchdir]` that sends a train along it,
    /// and its two ends (the object's own frame).
    pub paths: Vec<(i32, Option<i32>, [DVec3; 2])>,
}

impl SwitchFile {
    fn of(o: &omsi_scenery::SceneryObject) -> SwitchFile {
        let paths = o
            .paths
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let c = crate::lanes::object_path_curve(p);
                (p.kind, o.path_switch_dir.get(i).copied().flatten(), [c.point_at(0.0), c.point_at(c.length.max(0.0))])
            })
            .collect();
        SwitchFile { positions: o.switch, paths }
    }

    /// It sets points: a `[switch]` or a path with a `[switchdir]`.
    pub fn is_switch(&self) -> bool {
        self.positions.is_some() || self.paths.iter().any(|p| p.1.is_some())
    }
}

/// What is wrong with a switch object's data, for someone to read.
pub fn data_faults(f: &SwitchFile) -> Vec<String> {
    let mut out = Vec::new();
    let set: Vec<(usize, i32, [DVec3; 2])> = f.paths.iter().enumerate().filter_map(|(i, p)| p.1.map(|d| (i, d, p.2))).collect();
    if set.is_empty() {
        out.push(tr("[switch] but no path sets the points ([switchdir])", "[switch], но ни один путь не задаёт положение ([switchdir])").to_string());
        return out;
    }
    for (i, _, _) in set.iter().filter(|(i, _, _)| f.paths[*i].0 != 2) {
        out.push(format!("{} {i} {}", tr("[switchdir] on path", "[switchdir] у пути"), tr("that is no track", "который не рельсовый")));
    }
    if set.len() < 2 {
        out.push(tr("only one path sets the points: the train cannot be sent the other way", "положение задаёт только один путь: поезд нельзя направить по другому").to_string());
    } else if set.iter().all(|s| s.1 == set[0].1) {
        out.push(format!("{} {}: {}", tr("every [switchdir] is", "все [switchdir] равны"), set[0].1, tr("the points never change", "стрелка никогда не переводится")));
    }
    if let Some(n) = f.positions.filter(|n| *n > 0) {
        for (i, d, _) in set.iter().filter(|s| s.1 < 0 || s.1 >= n) {
            out.push(format!("{} {i}: [switchdir] {d}, [switch] {n}", tr("path", "путь")));
        }
    }
    // (the paths a train is sent along part at the toe: one end they all share)
    if set.len() >= 2 {
        let shared = set[0].2.iter().any(|p| set.iter().all(|s| s.2.iter().any(|q| (*q - *p).length() < TOE)));
        if !shared {
            out.push(tr("the paths that set the points do not part at one point", "пути, задающие положение, не расходятся из одной точки").to_string());
        }
    }
    out
}

/// A track end that lies at the edge of the map: within `EDGE` of a side of its tile with no
/// tile beyond it, or off the map.
pub fn at_edge(p: DVec2, tiles: &HashSet<TileKey>) -> bool {
    let k = tile_of(p);
    if !tiles.contains(&k) {
        return true;
    }
    let local = p - tile_origin(k);
    let size = tile_size();
    [(local.x, (-1, 0)), (size - local.x, (1, 0)), (local.y, (0, -1)), (size - local.y, (0, 1))].iter().any(|(d, (dx, dy))| *d < EDGE && !tiles.contains(&(k.0 + dx, k.1 + dy)))
}

/// A buffer stop by its file's name (OMSI 2's `Prellbock`, a mod's `buffer stop`, a
/// Russian map's `tupik`).
pub fn is_buffer_stop(file: &str) -> bool {
    let f = file.rsplit(['\\', '/']).next().unwrap_or(file).to_lowercase();
    ["prellbock", "buffer", "bumper", "gleisabschluss", "stopblock", "tupik", "upor"].iter().any(|w| f.contains(w))
}

/// What the rail lanes show.
#[derive(Debug, Clone, PartialEq)]
pub enum Finding {
    /// A track (a spline's, or an object's that is no switch) ends here, joined to nothing.
    OpenEnd { tile: TileKey, id: i64, at: DVec2 },
    /// A switch object's path ends here, joined to nothing.
    OpenBranch { tile: TileKey, id: i64, at: DVec2 },
    /// Tracks part ways here (at the end of this piece) with no switch object setting which.
    Branch { tile: TileKey, id: i64, at: DVec2, ways: usize },
}

/// The open ends and the branches without a switch of the map's rail lanes. `switches`:
/// the switch objects' files by (tile, IDCode); `buffers`: where buffer stops stand.
pub fn findings(net: &Network, switches: &HashMap<(TileKey, i64), &SwitchFile>, tiles: &HashSet<TileKey>, buffers: &[DVec2]) -> Vec<Finding> {
    let rail = |i: usize| net.lanes[i].rail && !net.lanes[i].against;
    let mut fed = vec![false; net.lanes.len()];
    for (i, l) in net.lanes.iter().enumerate().filter(|(i, _)| rail(*i)) {
        for &j in l.next.iter().filter(|&&j| rail(j) && j != i) {
            fed[j] = true;
        }
    }
    let closed = |p: DVec2| at_edge(p, tiles) || buffers.iter().any(|b| (*b - p).length() < BUFFER);
    // (one end of a piece once: the rails of a double track, the two ways along a rail)
    let mut ends: Vec<((TileKey, i64), DVec2)> = Vec::new();
    let mut out = Vec::new();
    for (i, l) in net.lanes.iter().enumerate().filter(|(i, _)| rail(*i)) {
        let open_end = (!l.next.iter().any(|&j| rail(j))).then(|| l.pts.last().unwrap().truncate());
        let open_start = (!fed[i]).then(|| l.pts[0].truncate());
        for p in open_end.into_iter().chain(open_start) {
            let key = (l.key.tile, l.key.id);
            if closed(p) || ends.iter().any(|(k, q)| *k == key && (*q - p).length() < SAME_END) {
                continue;
            }
            ends.push((key, p));
            let (tile, id) = key;
            out.push(if switches.contains_key(&key) { Finding::OpenBranch { tile, id, at: p } } else { Finding::OpenEnd { tile, id, at: p } });
        }
    }
    // tracks parting: the pieces a lane runs on into, unless they are paths of one switch
    // object (its own paths part where it sets the points, and its branches' ends lie close
    // enough to run on into each other's next path)
    let mut parts: Vec<DVec2> = Vec::new();
    for (i, l) in net.lanes.iter().enumerate().filter(|(i, _)| rail(*i)) {
        let keys: HashSet<_> = l.next.iter().filter(|&&j| rail(j) && j != i).map(|&j| net.lanes[j].key).collect();
        if keys.len() < 2 {
            continue;
        }
        let things: HashSet<(TileKey, i64)> = keys.iter().map(|k| (k.tile, k.id)).collect();
        let one_switch = things.len() == 1 && things.iter().all(|k| switches.contains_key(k));
        let at = l.pts.last().unwrap().truncate();
        if one_switch || parts.iter().any(|q| (*q - at).length() < SAME_END) {
            continue;
        }
        parts.push(at);
        out.push(Finding::Branch { tile: l.key.tile, id: l.key.id, at, ways: keys.len() });
    }
    out
}

/// The rail issues of the map (on the check's thread).
pub fn issues(d: &Document, roots: &[PathBuf], out: &mut Vec<Issue>) {
    let mut files = Files::new(roots.to_vec());
    let net = Network::build(d, &mut files);
    if !net.lanes.iter().any(|l| l.rail) {
        return;
    }
    // the objects with tracks of their own: which set points, and their files' data
    let rail_ids: HashSet<(TileKey, i64)> = net.lanes.iter().filter(|l| l.rail && !l.spline).map(|l| (l.key.tile, l.key.id)).collect();
    let mut sco: HashMap<String, Option<SwitchFile>> = HashMap::new();
    let mut names: HashMap<(TileKey, i64), String> = HashMap::new();
    let mut buffers = Vec::new();
    for (k, t) in &d.tiles {
        let org = tile_origin(*k);
        for o in &t.tile.objects {
            if is_buffer_stop(&o.file) {
                buffers.push(org + DVec2::new(o.pos[0], o.pos[1]));
            }
            if !rail_ids.contains(&(*k, o.id)) {
                continue;
            }
            names.insert((*k, o.id), o.file.clone());
            sco.entry(o.file.to_lowercase()).or_insert_with(|| crate::check::find_file(&o.file, roots).and_then(|p| omsi_scenery::SceneryObject::load(&p).ok()).map(|o| SwitchFile::of(&o)));
        }
        for s in t.tile.splines.iter().filter(|s| !s.deleted) {
            names.insert((*k, s.id), s.file.clone());
        }
    }
    let switches: HashMap<(TileKey, i64), &SwitchFile> = names.iter().filter_map(|(key, file)| sco.get(&file.to_lowercase())?.as_ref().filter(|f| f.is_switch()).map(|f| (*key, f))).collect();
    let tiles: HashSet<TileKey> = d.tiles.keys().copied().collect();
    let name = |key: &(TileKey, i64)| names.get(key).map(|f| f.rsplit(['\\', '/']).next().unwrap_or(f).to_string()).unwrap_or_default();
    let sel = |tile: TileKey, id: i64| if rail_ids.contains(&(tile, id)) { Sel::Object(tile, id) } else { Sel::Spline(tile, id) };
    let mut listed: HashMap<Kind, usize> = HashMap::new();
    let mut push = |out: &mut Vec<Issue>, it: Issue| {
        let n = listed.entry(it.kind).or_default();
        *n += 1;
        if *n <= crate::check::LIST {
            out.push(it);
        }
    };
    for f in findings(&net, &switches, &tiles, &buffers) {
        let it = match f {
            Finding::OpenEnd { tile, id, at } => Issue { severity: Severity::Warning, kind: Kind::RailEnd, title: name(&(tile, id)), detail: format!("IDCode {id}"), at: Some(at), sel: Some(sel(tile, id)), fix: None },
            Finding::OpenBranch { tile, id, at } => Issue { severity: Severity::Warning, kind: Kind::SwitchBranch, title: name(&(tile, id)), detail: format!("IDCode {id}"), at: Some(at), sel: Some(Sel::Object(tile, id)), fix: None },
            Finding::Branch { tile, id, at, ways } => Issue { severity: Severity::Warning, kind: Kind::BranchNoSwitch, title: name(&(tile, id)), detail: format!("{ways} {}", tr("tracks go on, no switch sets which", "пути расходятся, стрелки нет")), at: Some(at), sel: Some(sel(tile, id)), fix: None },
        };
        push(out, it);
    }
    // a switch file's faults once, where it is first used
    let mut seen: HashSet<String> = HashSet::new();
    let mut used: Vec<(&(TileKey, i64), &&SwitchFile)> = switches.iter().collect();
    used.sort_by_key(|(k, _)| **k);
    for (key, f) in used {
        let file = names[key].to_lowercase();
        if !seen.insert(file) {
            continue;
        }
        let at = net.by_key.iter().find(|(k, _)| (k.tile, k.id) == *key).and_then(|(_, l)| l.first()).map(|&l| net.lanes[l].pts[0].truncate());
        for fault in data_faults(f) {
            push(out, Issue { severity: Severity::Error, kind: Kind::SwitchData, title: name(key), detail: fault, at, sel: Some(Sel::Object(key.0, key.1)), fix: None });
        }
    }
}

pub fn label(k: Kind) -> &'static str {
    match k {
        Kind::RailEnd => tr("Tracks ending in the open", "Пути, обрывающиеся в никуда"),
        Kind::SwitchBranch => tr("Switch branches leading nowhere", "Ветви стрелок, ведущие в никуда"),
        Kind::SwitchData => tr("Switches whose data cannot work", "Стрелки с неработающими данными"),
        _ => tr("Tracks parting without a switch", "Развилки путей без стрелки"),
    }
}

pub fn help(k: Kind) -> &'static str {
    match k {
        Kind::RailEnd => tr("A track ends here joined to no other (the ends must meet within 1.5 m, running on within 40°), away from the edge of the map and from any buffer stop: a tram or train runs off its end. Join it to the track it should run on into, or put a buffer stop there.", "Путь кончается, ни с чем не соединившись (концы должны сходиться не дальше 1,5 м и под углом до 40°), вдали от края карты и без упора: трамвай или поезд съедет с его конца. Соедините его с путём, на который он должен переходить, или поставьте там упор."),
        Kind::SwitchBranch => tr("A branch of a switch object leads on to no track: a train sent that way runs off its end. Lay a track from the branch, or draw the track off another one so that openMapper lays the switch.", "Ветвь стрелки не переходит ни в какой путь: поезд, направленный туда, съедет с её конца. Проложите путь от ветви или отведите путь от другого, чтобы openMapper сам поставил стрелку."),
        Kind::SwitchData => tr("A switch object's file is not right: its paths set the points ([switchdir] after a [path]) so that the game cannot send a train both ways. It needs at least two tracks parting at its toe, each with its own [switchdir] within the [switch]'s positions. Use another switch, or put the file right.", "Файл объекта стрелки неверен: его пути задают положение ([switchdir] после [path]) так, что игра не может направить поезд в обе стороны. Нужны как минимум два рельсовых пути, расходящихся от остряков, у каждого свой [switchdir] в пределах положений [switch]. Возьмите другую стрелку или исправьте файл."),
        _ => tr("Two or more tracks go on from the end of one, and no switch object stands there to set which: trams and trains cannot be sent one way or the other. Draw the branch off the track with the Tracks tool (it lays a switch), or put a switch object there and join the tracks to it.", "От конца одного пути отходят два или больше, и стрелки, задающей направление, там нет: трамвай или поезд нельзя направить ни туда, ни сюда. Отведите ветвь инструментом «Рельсы» (он ставит стрелку) или поставьте там объект стрелки и соедините с ним пути."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::timetable::network::PathKey;

    fn line(a: DVec2, b: DVec2) -> Vec<DVec3> {
        (0..=10).map(|i| (a + (b - a) * i as f64 / 10.0).extend(0.0)).collect()
    }

    /// Tracks: (id, from, to, the path of an object or a spline's path 0).
    fn net(tracks: &[(i64, DVec2, DVec2, Option<usize>)]) -> Network {
        let mut n = Network::default();
        for (id, a, b, obj) in tracks {
            let key = PathKey { tile: (0, 0), id: *id, path: obj.unwrap_or(0) };
            n.add(key, line(*a, *b), (*b - *a).length(), 0, 2, (obj.is_none(), true));
        }
        n.link();
        n
    }

    fn tiles() -> HashSet<TileKey> {
        [-1, 0, 1].iter().flat_map(|x| [-1, 0, 1].map(|y| (*x, y))).collect()
    }

    fn v(x: f64, y: f64) -> DVec2 {
        DVec2::new(x, y)
    }

    #[test]
    fn an_open_track_end_is_found_but_not_at_the_edge_or_a_buffer_stop() {
        // a track from the middle of the map to its western edge, one ending in the open
        let n = net(&[(1, v(150.0, 150.0), v(-tile_size() + 10.0, 150.0), None), (2, v(150.0, 150.0), v(150.0, 60.0), None)]);
        let found = findings(&n, &HashMap::new(), &tiles(), &[]);
        let ends: Vec<_> = found.iter().filter_map(|f| if let Finding::OpenEnd { id, at, .. } = f { Some((*id, *at)) } else { None }).collect();
        // (both meet at 150, 150 at an angle: each open there too)
        assert!(ends.iter().any(|(id, at)| *id == 2 && (*at - v(150.0, 60.0)).length() < 0.1), "{ends:?}");
        assert!(!ends.iter().any(|(_, at)| at.x < -tile_size() + 20.0), "the end at the map's edge is closed: {ends:?}");
        // one end once, not once for each way along it
        assert_eq!(ends.iter().filter(|(id, at)| *id == 2 && (*at - v(150.0, 60.0)).length() < 0.1).count(), 1);
        let found = findings(&n, &HashMap::new(), &tiles(), &[v(150.0, 50.0)]);
        assert!(!found.iter().any(|f| matches!(f, Finding::OpenEnd { id: 2, at, .. } if at.y < 100.0)), "a buffer stop closes it");
    }

    #[test]
    fn joined_tracks_have_no_open_end_between_them() {
        let n = net(&[(1, v(0.0, 150.0), v(150.0, 150.0), None), (2, v(150.0, 150.0), v(250.0, 150.0), None)]);
        let found = findings(&n, &HashMap::new(), &tiles(), &[]);
        assert!(!found.iter().any(|f| matches!(f, Finding::OpenEnd { at, .. } if (*at - v(150.0, 150.0)).length() < 1.0)), "{found:?}");
        assert!(found.iter().any(|f| matches!(f, Finding::OpenEnd { id: 2, .. })));
    }

    fn switch(dirs: [Option<i32>; 2]) -> SwitchFile {
        let toe = DVec3::ZERO;
        SwitchFile { positions: Some(2), paths: vec![(2, dirs[0], [toe, DVec3::new(0.0, 27.0, 0.0)]), (2, dirs[1], [toe, DVec3::new(-1.2, 21.0, 0.0)])] }
    }

    #[test]
    fn tracks_parting_need_a_switch_object() {
        // two splines go on from the end of one
        let n = net(&[(1, v(0.0, 150.0), v(100.0, 150.0), None), (2, v(100.0, 150.0), v(200.0, 150.0), None), (3, v(100.0, 150.0), v(200.0, 170.0), None)]);
        let found = findings(&n, &HashMap::new(), &tiles(), &[]);
        assert!(found.iter().any(|f| matches!(f, Finding::Branch { id: 1, ways: 2, .. })), "{found:?}");
        // the paths of a switch object that each set the points part as they should
        let n = net(&[(1, v(0.0, 150.0), v(100.0, 150.0), None), (9, v(100.0, 150.0), v(127.0, 150.0), Some(0)), (9, v(100.0, 150.0), v(121.0, 155.0), Some(1))]);
        let sw = switch([Some(0), Some(1)]);
        let switches: HashMap<(TileKey, i64), &SwitchFile> = [(((0, 0), 9), &sw)].into_iter().collect();
        let found = findings(&n, &switches, &tiles(), &[]);
        assert!(!found.iter().any(|f| matches!(f, Finding::Branch { .. })), "{found:?}");
        // and its heels lead nowhere
        assert_eq!(found.iter().filter(|f| matches!(f, Finding::OpenBranch { id: 9, .. })).count(), 2, "{found:?}");
        // as OMSI 2's EW190 has it: the straight and the curve end 0.26 m apart, each running on
        // into both paths after them; inside the switch that is no branch
        let n = net(&[
            (9, v(100.0, 150.0), v(110.0, 150.0), Some(0)),
            (9, v(110.0, 150.0), v(127.0, 150.0), Some(1)),
            (9, v(100.0, 150.0), v(109.99, 149.74), Some(2)),
            (9, v(109.99, 149.74), v(121.0, 147.0), Some(3)),
        ]);
        assert!(!findings(&n, &switches, &tiles(), &[]).iter().any(|f| matches!(f, Finding::Branch { .. })));
        assert!(findings(&n, &HashMap::new(), &tiles(), &[]).iter().any(|f| matches!(f, Finding::Branch { .. })), "an object that sets no points");
    }

    #[test]
    fn a_switch_file_is_checked() {
        assert!(data_faults(&switch([Some(0), Some(1)])).is_empty());
        assert_eq!(data_faults(&switch([Some(0), None])).len(), 1);
        assert_eq!(data_faults(&switch([Some(1), Some(1)])).len(), 1);
        assert_eq!(data_faults(&switch([Some(0), Some(2)])).len(), 1, "beyond the [switch]'s two positions");
        assert_eq!(data_faults(&SwitchFile { positions: Some(2), paths: vec![(2, None, [DVec3::ZERO; 2])] }).len(), 1);
        let mut apart = switch([Some(0), Some(1)]);
        apart.paths[1].2 = [DVec3::new(3.0, 0.0, 0.0), DVec3::new(3.0, 20.0, 0.0)];
        assert_eq!(data_faults(&apart).len(), 1);
        let mut street = switch([Some(0), Some(1)]);
        street.paths[1].0 = 0;
        assert_eq!(data_faults(&street).len(), 1);
    }

    #[test]
    fn buffer_stops_and_the_map_edge() {
        assert!(is_buffer_stop("Sceneryobjects\\Railroad_RUE\\Prellbock.sco"));
        assert!(!is_buffer_stop("Sceneryobjects\\Railroad_RUE\\EW190_L_S49_0_0.sco"));
        let t: HashSet<TileKey> = [(0, 0), (1, 0)].into_iter().collect();
        assert!(at_edge(v(10.0, 150.0), &t));
        assert!(!at_edge(v(tile_size() - 10.0, 150.0), &t), "a tile lies beyond");
        assert!(!at_edge(v(150.0, 150.0), &t));
        assert!(at_edge(v(150.0, -5.0), &t), "off the map");
    }
}
