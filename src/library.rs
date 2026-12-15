//! The asset library: every scenery object and spline type of the installation and the
//! content folder, sorted into a few plain categories a beginner can find things in.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};

use crate::i18n::tr;
use crate::install::Roots;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    Object,
    Spline,
}

/// What an asset is, read from its own file (its OMSI tags and traffic paths), never from
/// its name: how it is organised is left to its folder (see `Asset::dir`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    // objects
    /// Anything to look at (buildings, plants, street furniture...: their folders say which).
    Objects,
    /// `[tree]`: a tree card of a texture.
    Trees,
    /// `[busstop]` and `[entrypoint]`.
    Stops,
    /// Has `[splinehelper]`s or traffic lights: a junction or crossing piece.
    Junctions,
    // splines
    /// Carries a street lane.
    Roads,
    /// Carries a rail lane.
    Tracks,
    /// Carries only footway lanes.
    Paths,
    /// Visible, no lanes: fences, walls, kerbs, embankments.
    Decoration,
    /// Not meant to be seen: AI-only splines and helpers (`[onlyeditor]`, no visible
    /// profile, no mesh), help arrows, parking spaces and sound sources.
    Technical,
}

impl Category {
    pub const OBJECTS: [Category; 5] = [Category::Objects, Category::Trees, Category::Stops, Category::Junctions, Category::Technical];
    pub const SPLINES: [Category; 5] = [Category::Roads, Category::Tracks, Category::Paths, Category::Decoration, Category::Technical];

    pub fn label(self) -> &'static str {
        match self {
            Category::Objects => tr("Objects", "Объекты"),
            Category::Trees => tr("Trees", "Деревья"),
            Category::Stops => tr("Stops and start points", "Остановки и точки старта"),
            Category::Junctions => tr("Junctions", "Перекрёстки"),
            Category::Roads => tr("Roads", "Дороги"),
            Category::Tracks => tr("Tracks", "Рельсы"),
            Category::Paths => tr("Footpaths", "Тротуары"),
            Category::Decoration => tr("Fences, walls, kerbs", "Заборы, стены, бордюры"),
            Category::Technical => tr("Technical (AI, helpers)", "Технические (ИИ, хелперы)"),
        }
    }

    pub fn icon(self) -> crate::icons::Icon {
        use crate::icons::Icon;
        match self {
            Category::Objects => Icon::Building,
            Category::Trees => Icon::Tree,
            Category::Stops => Icon::Bus,
            Category::Junctions => Icon::Junction,
            Category::Roads => Icon::Road,
            Category::Tracks => Icon::Tram,
            Category::Paths => Icon::Walk,
            Category::Decoration => Icon::Fence,
            Category::Technical => Icon::Construction,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Asset {
    pub kind: Kind,
    /// Path relative to its content root, with OMSI's backslashes (what a map file names).
    pub rel: String,
    pub name: String,
    /// Its folder below `Sceneryobjects` / `Splines` ("Streetobjects_MC\\Lampen"): the
    /// catalogue's tree.
    pub dir: String,
    pub category: Category,
    /// Lower-case text searched in.
    pub haystack: String,
    /// From the content folder (a mod or an import).
    pub from_content: bool,
    // objects
    pub is_bus_stop: bool,
    pub is_entry_point: bool,
    /// `[carpark_p]`: a place for a parked car.
    pub is_car_park: bool,
    pub abs_height: bool,
    /// Lights the ground round it at night (`[maplight]`: a street lamp).
    pub lamp: bool,
    /// A signal head (`[trafficlight]`, no program of its own): it lights only when linked to
    /// a crossing (`[varparent]`).
    pub light_head: bool,
    /// Runs a traffic light program (`[traffic_light]`s): a crossing signal heads link to.
    pub light_program: bool,
    /// Has `[splinehelper]` points: a junction or crossing piece that splines snap to.
    pub helpers: Vec<omsi_scenery::sco::SplineHelper>,
    /// How many `[path]`s it has: only an object with paths can be a crossing the editor
    /// works on, whatever else it holds (a signal head is in Junctions too, and has none).
    pub paths: usize,
    // splines
    /// Half the width of the drawn profile (m).
    pub half_width: f32,
    pub lanes: (u8, u8, u8),
    /// Each `[path]` in its order (what a path rule's number counts): its kind (0 cars, 1
    /// pedestrians, 2 rail) and the way it runs (0 along the spline, 1 against, 2 both).
    pub spline_paths: Vec<(i32, i32)>,
}

/// Messages of the background scan.
pub enum ScanMsg {
    Found(Vec<Asset>),
    Done,
}

#[derive(Default)]
pub struct Library {
    pub assets: Vec<Asset>,
    pub scanning: bool,
    rx: Option<mpsc::Receiver<ScanMsg>>,
    /// Where each asset is in `assets`, by its lower-case path (`find` is asked many times
    /// a frame).
    index: HashMap<String, usize, std::hash::BuildHasherDefault<Fx>>,
    /// A scan begun again over a catalogue already read: what it finds is kept aside until it
    /// is done, and the catalogue stays whole meanwhile (it was emptied and filled again from
    /// nothing, which on a big installation took many minutes, #168).
    incoming: Option<Vec<Asset>>,
    /// Files taken in with `add_file` while such a scan runs: they may be behind where it has
    /// walked already, and are laid over what it found.
    added_while_scanning: Vec<(Asset, bool)>,
    /// Tells the running scan to stop (another one begun, or the library dropped).
    stop: Arc<AtomicBool>,
}

impl Drop for Library {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The hash of the index: Fx's multiply and rotate, a good deal quicker than SipHash on a
/// path of fifty bytes asked for thousands of times a frame.
#[derive(Default)]
pub struct Fx(u64);

impl std::hash::Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        const K: u64 = 0x517c_c1b7_2722_0a95;
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.0 = (self.0.rotate_left(5) ^ u64::from_le_bytes(c.try_into().unwrap())).wrapping_mul(K);
        }
        for &b in chunks.remainder() {
            self.0 = (self.0.rotate_left(5) ^ b as u64).wrapping_mul(K);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

impl Library {
    /// Scan both roots in the background.
    /// The catalogue already read stays as it is until the new scan is done. A scan still
    /// running is stopped: they did not, and each change on disk began one more walk of the
    /// whole installation beside the others (#168).
    pub fn start_scan(&mut self, roots: &Roots) {
        self.stop.store(true, Ordering::Relaxed);
        self.stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let dirs: Vec<(PathBuf, bool)> = vec![(roots.content.clone(), true), (roots.omsi.clone(), false)];
        let stop = self.stop.clone();
        std::thread::spawn(move || scan(dirs, tx, &stop));
        self.incoming = (!self.assets.is_empty()).then(Vec::new);
        self.added_while_scanning.clear();
        self.rx = Some(rx);
        self.scanning = true;
    }

    /// The objects and splines among files that changed on disk read again (one changed or
    /// came), or taken out (one went), in place of a scan of everything. Whether the
    /// catalogue changed.
    pub fn apply_changes(&mut self, roots: &Roots, changed: &[(PathBuf, bool)]) -> bool {
        let mut any = false;
        for (path, _) in changed {
            let Some((root, from_content, kind)) = place_of(roots, path) else { continue };
            let Some(rel) = path.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('/', "\\")) else { continue };
            let key = rel.to_lowercase();
            let held = self.index.get(&key).map(|&i| self.assets[i].from_content);
            if path.is_file() {
                // (the content folder's copy hides the installation's)
                if held == Some(true) && !from_content {
                    continue;
                }
                // (one that cannot be read, half written perhaps, stays as it was)
                let Some(a) = describe(root, path, kind, from_content) else { continue };
                if self.incoming.is_some() {
                    self.added_while_scanning.push((a.clone(), from_content));
                }
                any |= self.put(Some(a), &key);
            } else if held == Some(from_content) {
                // gone: where the content folder's copy went, the installation's shows again
                let under = from_content.then(|| path.strip_prefix(root).ok().map(|r| roots.omsi.join(r))).flatten().filter(|p| p.is_file());
                any |= self.put(under.and_then(|p| describe(&roots.omsi, &p, kind, false)), &key);
            }
        }
        if any {
            self.assets.sort_by_cached_key(|a| a.name.to_lowercase());
            self.index = self.assets.iter().enumerate().map(|(i, a)| (a.rel.to_lowercase(), i)).collect();
        }
        any
    }

    /// `a` in place of what the catalogue holds under `key` (None: taken out). Whether
    /// anything changed.
    fn put(&mut self, a: Option<Asset>, key: &str) -> bool {
        match (self.index.get(key).copied(), a) {
            (Some(i), Some(a)) => self.assets[i] = a,
            (None, Some(a)) => {
                self.index.insert(key.to_string(), self.assets.len());
                self.assets.push(a);
            }
            (Some(i), None) => {
                self.assets.remove(i);
                self.index = self.assets.iter().enumerate().map(|(i, a)| (a.rel.to_lowercase(), i)).collect();
            }
            (None, None) => return false,
        }
        true
    }

    /// Take what the scan found so far.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        // (taken out while it is read: what came is laid into the catalogue meanwhile)
        if let Some(rx) = self.rx.take() {
            while let Ok(m) = rx.try_recv() {
                match m {
                    ScanMsg::Found(v) => {
                        if let Some(inc) = &mut self.incoming {
                            inc.extend(v);
                            continue;
                        }
                        for a in v {
                            // the content folder's copy hides the installation's
                            let key = a.rel.to_lowercase();
                            if !self.index.contains_key(&key) {
                                self.index.insert(key, self.assets.len());
                                self.assets.push(a);
                            }
                        }
                        changed = true;
                    }
                    ScanMsg::Done => {
                        self.scanning = false;
                        if let Some(inc) = self.incoming.take() {
                            // (the content folder was walked first: its copy hides the installation's)
                            let mut seen = std::collections::HashSet::new();
                            self.assets = inc.into_iter().filter(|a| seen.insert(a.rel.to_lowercase())).collect();
                            self.index = self.assets.iter().enumerate().map(|(i, a)| (a.rel.to_lowercase(), i)).collect();
                            for (a, from_content) in std::mem::take(&mut self.added_while_scanning) {
                                let key = a.rel.to_lowercase();
                                if from_content || self.index.get(&key).is_none_or(|&i| !self.assets[i].from_content) {
                                    self.put(Some(a), &key);
                                }
                            }
                        }
                        self.assets.sort_by_cached_key(|a| a.name.to_lowercase());
                        self.index = self.assets.iter().enumerate().map(|(i, a)| (a.rel.to_lowercase(), i)).collect();
                        changed = true;
                    }
                }
            }
            self.rx = Some(rx);
        }
        changed
    }

    /// The index rebuilt after a test pushed assets straight into `assets`.
    #[cfg(test)]
    pub fn reindex_for_tests(&mut self) {
        self.index = self.assets.iter().enumerate().map(|(i, a)| (a.rel.to_lowercase(), i)).collect();
    }

    /// A file written while the editor runs (a road type of one's own, a made object) taken into
    /// the catalogue at once, replacing what it said of that file before.
    pub fn add_file(&mut self, root: &Path, path: &Path, kind: Kind) -> bool {
        let Some(a) = describe(root, path, kind, true) else { return false };
        if self.incoming.is_some() {
            self.added_while_scanning.push((a.clone(), true));
        }
        let key = a.rel.to_lowercase();
        match self.index.get(&key) {
            Some(&i) => self.assets[i] = a,
            None => {
                self.index.insert(key, self.assets.len());
                self.assets.push(a);
            }
        }
        true
    }

    pub fn find(&self, rel: &str) -> Option<&Asset> {
        // (an ASCII path, nearly all of them, is lower-cased on the stack: no allocation)
        let mut buf = [0u8; 192];
        let i = if rel.is_ascii() && rel.len() <= buf.len() {
            let low = &mut buf[..rel.len()];
            low.copy_from_slice(rel.as_bytes());
            low.make_ascii_lowercase();
            self.index.get(std::str::from_utf8(low).unwrap_or(""))
        } else {
            self.index.get(&rel.to_lowercase())
        };
        i.and_then(|&i| self.assets.get(i))
    }

    /// Assets of a kind and category matching a search (words in any order).
    /// The junction pieces road type `road` can be joined to: those with a place made for it
    /// (`fits`), else, when none is, every piece that has places for roads at all.
    pub fn junction_pieces(&self, road: &str) -> (Vec<&Asset>, bool) {
        let norm = |p: &str| p.replace('/', "\\").to_lowercase();
        let road = norm(road);
        let pieces: Vec<&Asset> = self.assets.iter().filter(|a| a.kind == Kind::Object && !a.helpers.is_empty()).collect();
        let fitting: Vec<&Asset> = pieces.iter().copied().filter(|a| a.helpers.iter().any(|h| norm(&h.spline) == road)).collect();
        if fitting.is_empty() { (pieces, false) } else { (fitting, true) }
    }

    pub fn filter<'a>(&'a self, kind: Kind, cat: Option<Category>, search: &str) -> impl Iterator<Item = &'a Asset> + 'a + use<'a> {
        let words: Vec<String> = search.to_lowercase().split_whitespace().map(str::to_string).collect();
        self.assets
            .iter()
            .filter(move |a| a.kind == kind && cat.map(|c| c == a.category).unwrap_or(true) && words.iter().all(|w| a.haystack.contains(w)))
    }

    pub fn count(&self, kind: Kind, cat: Category) -> usize {
        self.assets.iter().filter(|a| a.kind == kind && a.category == cat).count()
    }
}

/// Where a file of the catalogue's kinds lies: its root, whether that is the content folder,
/// and what it is (None: not an object or spline below Sceneryobjects or Splines).
fn place_of<'a>(roots: &'a Roots, path: &Path) -> Option<(&'a Path, bool, Kind)> {
    let (root, from_content) = if path.starts_with(&roots.content) { (roots.content.as_path(), true) } else if path.starts_with(&roots.omsi) { (roots.omsi.as_path(), false) } else { return None };
    let top = path.strip_prefix(root).ok()?.components().next()?.as_os_str().to_string_lossy().to_string();
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    let kind = match ext.as_str() {
        "sco" if top.eq_ignore_ascii_case("Sceneryobjects") => Kind::Object,
        "sli" if top.eq_ignore_ascii_case("Splines") => Kind::Spline,
        _ => return None,
    };
    Some((root, from_content, kind))
}

fn scan(dirs: Vec<(PathBuf, bool)>, tx: mpsc::Sender<ScanMsg>, stop: &AtomicBool) {
    for (root, from_content) in dirs {
        for (sub, ext, kind) in [("Splines", "sli", Kind::Spline), ("Sceneryobjects", "sco", Kind::Object)] {
            let Some(base) = find_child(&root, sub) else { continue };
            let mut files = Vec::new();
            walk(&base, ext, &mut files, stop);
            let mut batch = Vec::new();
            for f in files {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(a) = describe(&root, &f, kind, from_content) {
                    batch.push(a);
                }
                // (nobody listens any more: another scan took this one's place)
                if batch.len() >= 64 && tx.send(ScanMsg::Found(std::mem::take(&mut batch))).is_err() {
                    return;
                }
            }
            if tx.send(ScanMsg::Found(batch)).is_err() {
                return;
            }
        }
    }
    let _ = tx.send(ScanMsg::Done);
}

/// A folder's child of that name whatever its case.
fn find_child(dir: &Path, name: &str) -> Option<PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).find(|p| p.is_dir() && p.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case(name)).unwrap_or(false))
}

fn walk(dir: &Path, ext: &str, out: &mut Vec<PathBuf>, stop: &AtomicBool) {
    if stop.load(Ordering::Relaxed) {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, ext, out, stop);
        } else if p.extension().map(|x| x.to_string_lossy().eq_ignore_ascii_case(ext)).unwrap_or(false) {
            out.push(p);
        }
    }
}

/// "str_2spur_11m_SeeburgerStr1" > "Str 2spur 11m SeeburgerStr1".
fn pretty(stem: &str) -> String {
    let s = stem.replace(['_', '-'], " ");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

/// A catalogue of road splines of the given half widths, for tests.
#[cfg(test)]
pub fn roads_for_tests(list: &[(&str, f32)]) -> Library {
    let mut lib = Library::default();
    for (rel, half) in list {
        let a = Asset {
            kind: Kind::Spline,
            rel: rel.to_string(),
            name: rel.to_string(),
            dir: String::new(),
            category: Category::Roads,
            haystack: String::new(),
            from_content: false,
            is_bus_stop: false,
            is_entry_point: false,
            is_car_park: false,
            abs_height: false,
            lamp: false,
            light_head: false,
            light_program: false,
            helpers: Vec::new(),
            paths: 0,
            half_width: *half,
            lanes: (0, 0, 0),
            spline_paths: Vec::new(),
        };
        lib.assets.push(a);
    }
    lib.index = lib.assets.iter().enumerate().map(|(i, a)| (a.rel.to_lowercase(), i)).collect();
    lib
}

fn describe(root: &Path, path: &Path, kind: Kind, from_content: bool) -> Option<Asset> {
    let rel = path.strip_prefix(root).ok()?.to_string_lossy().replace('/', "\\");
    let stem = path.file_stem()?.to_string_lossy().to_string();
    let folder = path.parent().and_then(|p| p.file_name()).map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
    let parts: Vec<&str> = rel.split('\\').collect();
    let dir = if parts.len() > 2 { parts[1..parts.len() - 1].join("\\") } else { String::new() };
    let mut a = Asset {
        kind,
        rel: rel.clone(),
        name: pretty(&stem),
        dir,
        category: Category::Objects,
        haystack: String::new(),
        from_content,
        is_bus_stop: false,
        is_entry_point: false,
        is_car_park: false,
        abs_height: false,
        lamp: false,
        light_head: false,
        light_program: false,
        helpers: Vec::new(),
        paths: 0,
        half_width: 0.0,
        lanes: (0, 0, 0),
        spline_paths: Vec::new(),
    };
    let mut groups = String::new();
    match kind {
        Kind::Object => {
            let sco = match omsi_scenery::SceneryObject::load(path) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("catalogue: {} cannot be read: {e}", path.display());
                    return None;
                }
            };
            if !sco.friendly_name.trim().is_empty() {
                a.name = sco.friendly_name.trim().to_string();
            }
            groups = sco.groups.join(" ").to_lowercase();
            a.is_bus_stop = sco.is_bus_stop;
            a.is_entry_point = sco.is_entry_point;
            a.is_car_park = sco.is_car_park;
            a.abs_height = sco.absolute_height();
            a.lamp = !sco.map_lights.is_empty();
            // (a head whose script gives its first label a meaning of its own runs its own lamps:
            // it is linked as any object, its labels left alone, #164)
            a.light_head = sco.is_traffic_light && sco.traffic_lights.is_empty() && !crate::texts::first_label_is_own(&crate::texts::label_names(&sco.scripts.stringvarlists, &[]));
            a.light_program = !sco.traffic_lights.is_empty();
            a.helpers = sco.spline_helpers.clone();
            a.paths = sco.paths.len();
            let has_mesh = !sco.model.meshes.is_empty() || sco.model_file.is_some() || sco.tree.is_some();
            a.category = if sco.is_bus_stop || sco.is_entry_point {
                Category::Stops
            } else if sco.tree.is_some() {
                // (before what only the editor shows: a tree's helper box is `[onlyeditor]`,
                // its tree is seen in the game)
                Category::Trees
            } else if sco.only_editor || sco.is_help_arrow || sco.is_car_park || !has_mesh {
                Category::Technical
            } else if !sco.spline_helpers.is_empty() || sco.is_traffic_light || !sco.traffic_lights.is_empty() {
                Category::Junctions
            } else {
                Category::Objects
            };
        }
        Kind::Spline => {
            let sli = match omsi_scenery::Spline::load(path) {
                Ok(s) => s,
                Err(e) => {
                    log::warn!("catalogue: {} cannot be read: {e}", path.display());
                    return None;
                }
            };
            let mut w = 0.0f32;
            for p in &sli.profiles {
                for q in &p.points {
                    w = w.max(q.x.abs());
                }
            }
            a.half_width = w;
            let (mut st, mut sw, mut rl) = (0u8, 0u8, 0u8);
            for p in &sli.paths {
                match p.kind {
                    0 => st += 1,
                    1 => sw += 1,
                    2 => rl += 1,
                    _ => {}
                }
            }
            a.lanes = (st, sw, rl);
            a.spline_paths = sli.paths.iter().map(|p| (p.kind, p.direction)).collect();
            let visible = sli.profiles.iter().any(|p| p.points.len() >= 2) && !sli.only_editor;
            a.category = if !visible {
                Category::Technical
            } else if rl > 0 {
                Category::Tracks
            } else if st > 0 {
                Category::Roads
            } else if sw > 0 {
                Category::Paths
            } else {
                Category::Decoration
            };
        }
    }
    a.haystack = format!("{} {} {} {}", a.name, rel, groups, folder).to_lowercase();
    Some(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(tag: &str) -> Roots {
        let dir = std::env::temp_dir().join(format!("openmapper-lib-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let r = Roots { omsi: dir.join("omsi"), content: dir.join("content") };
        std::fs::create_dir_all(r.omsi.join("Sceneryobjects").join("Old")).unwrap();
        std::fs::create_dir_all(r.content.join("Sceneryobjects").join("Old")).unwrap();
        r
    }

    fn sco(path: &Path, name: &str) {
        std::fs::write(path, format!("[friendlyname]\n{name}\n")).unwrap();
    }

    fn read(lib: &mut Library) {
        let start = std::time::Instant::now();
        while lib.scanning {
            lib.poll();
            assert!(start.elapsed().as_secs() < 30, "the scan does not end");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// A catalogue read again stays whole until the new one is done, and is then the new one:
    /// it was emptied, and on a big installation stood half filled for many minutes (#168).
    #[test]
    fn a_second_scan_keeps_the_catalogue_until_it_is_done() {
        let r = roots("rescan");
        sco(&r.omsi.join("Sceneryobjects").join("Old").join("a.sco"), "A");
        sco(&r.omsi.join("Sceneryobjects").join("Old").join("b.sco"), "B");
        let mut lib = Library::default();
        lib.start_scan(&r);
        read(&mut lib);
        assert_eq!(lib.assets.len(), 2);
        std::fs::remove_file(r.omsi.join("Sceneryobjects").join("Old").join("b.sco")).unwrap();
        sco(&r.omsi.join("Sceneryobjects").join("Old").join("c.sco"), "C");
        lib.start_scan(&r);
        // (another scan begun at once: the first one stops, the catalogue is still there)
        lib.start_scan(&r);
        assert_eq!(lib.assets.len(), 2);
        assert!(lib.find("Sceneryobjects\\Old\\b.sco").is_some());
        read(&mut lib);
        let names: Vec<&str> = lib.assets.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["A", "C"]);
        assert!(lib.find("Sceneryobjects\\Old\\c.sco").is_some() && lib.find("Sceneryobjects\\Old\\b.sco").is_none());
        let _ = std::fs::remove_dir_all(r.omsi.parent().unwrap());
    }

    /// Files that changed on disk are read again one by one: one that came is in the catalogue,
    /// one written to is read again, one that went is out, the content folder's copy hides the
    /// installation's and shows it again when it goes, and a texture is no business of it.
    #[test]
    fn changed_files_are_taken_in_one_by_one() {
        let r = roots("apply");
        let inst = r.omsi.join("Sceneryobjects").join("Old").join("house.sco");
        let own = r.content.join("Sceneryobjects").join("Old").join("house.sco");
        sco(&inst, "House");
        let mut lib = Library::default();
        lib.start_scan(&r);
        read(&mut lib);
        assert_eq!(lib.assets.len(), 1);
        // came
        let shed = r.omsi.join("Sceneryobjects").join("Old").join("shed.sco");
        sco(&shed, "Shed");
        assert!(lib.apply_changes(&r, &[(shed.clone(), true)]));
        assert_eq!(lib.find("Sceneryobjects\\Old\\shed.sco").map(|a| a.name.as_str()), Some("Shed"));
        // written to
        sco(&shed, "Garden shed");
        assert!(lib.apply_changes(&r, &[(shed.clone(), false)]));
        assert_eq!(lib.find("Sceneryobjects\\Old\\shed.sco").map(|a| a.name.as_str()), Some("Garden shed"));
        // the content folder's copy over the installation's, and gone again
        sco(&own, "My house");
        assert!(lib.apply_changes(&r, &[(own.clone(), true)]));
        assert_eq!(lib.find("Sceneryobjects\\Old\\house.sco").map(|a| (a.name.as_str(), a.from_content)), Some(("My house", true)));
        sco(&inst, "House, changed");
        assert!(!lib.apply_changes(&r, &[(inst.clone(), false)]), "hidden by the content folder's copy");
        std::fs::remove_file(&own).unwrap();
        assert!(lib.apply_changes(&r, &[(own.clone(), true)]));
        assert_eq!(lib.find("Sceneryobjects\\Old\\house.sco").map(|a| (a.name.as_str(), a.from_content)), Some(("House, changed", false)));
        // went
        std::fs::remove_file(&shed).unwrap();
        assert!(lib.apply_changes(&r, &[(shed.clone(), true)]));
        assert!(lib.find("Sceneryobjects\\Old\\shed.sco").is_none());
        assert_eq!(lib.assets.len(), 1);
        // a texture
        let tex = r.omsi.join("Sceneryobjects").join("Old").join("texture").join("wall.dds");
        assert!(!lib.apply_changes(&r, &[(tex, true)]));
        let _ = std::fs::remove_dir_all(r.omsi.parent().unwrap());
    }
}
