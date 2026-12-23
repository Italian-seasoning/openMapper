//! What the installation offers the generator, read once on the main thread (the models must be
//! loaded to know their sizes): buildings with their ground plans and heights, trees with their
//! heights and leaf kind, the stop objects, the textures roads are made with.

use std::path::PathBuf;

use glam::DVec2;

use crate::assets::Assets;
use crate::library::{Category, Kind, Library};

/// A building model.
#[derive(Clone, Debug)]
pub struct BuildingModel {
    pub rel: String,
    /// Width (its x), depth (its y), height (m).
    pub size: (f64, f64, f64),
    /// Its ground plan's middle in its own frame.
    pub centre: DVec2,
}

/// A tree model.
#[derive(Clone, Debug)]
pub struct TreeModel {
    pub rel: String,
    pub height: f64,
    /// Needle tree (fir, pine, spruce…), by its name.
    pub conifer: bool,
    /// A bush rather than a tree (low).
    pub bush: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Catalogue {
    pub buildings: Vec<BuildingModel>,
    pub trees: Vec<TreeModel>,
    pub bus_stop: Option<String>,
    pub tram_stop: Option<String>,
    /// Track splines for tram lines and railways.
    pub tram_track: Option<String>,
    pub rail_track: Option<String>,
    /// Roadway and paving textures the road maker makes the streets' types with.
    pub asphalt: Option<PathBuf>,
    pub paving: Option<PathBuf>,
    /// Street furniture: the models of each kind (sorted; the first is the usual one).
    pub props: Vec<(super::furniture::Prop, String)>,
    /// Ground textures by kind (as the map names them: `Texture\...`).
    pub grounds: Vec<(super::ground::Ground, String)>,
    /// Fence and wall splines (decoration).
    pub fence: Option<String>,
    pub wall: Option<String>,
}

/// Words in a folder or file name that make an object a building.
const BUILDING_WORDS: &[&str] = &["haus", "house", "build", "gebaeude", "gebäude", "wohn", "block", "home", "flat", "apartment", "shop", "laden", "store", "office", "buero", "factory", "fabrik", "halle", "hall", "garage", "church", "kirche", "school", "schule", "station", "bahnhof", "hotel", "villa", "khrush", "hrush", "panel", "dom", "zdan", "здан", "дом", "магаз", "industr", "warehouse", "lager", "barn", "scheune", "farm", "hof"];
const NOT_BUILDING: &[&str] = &["tree", "baum", "busstop", "haltestelle", "sign", "schild", "lamp", "laterne", "fence", "zaun", "car", "auto", "bench", "bank", "light", "ampel", "pole", "mast"];
const CONIFER: &[&str] = &["fir", "pine", "spruce", "conifer", "tanne", "kiefer", "fichte", "larch", "laerche", "lärche", "cedar", "cypress", "ель", "сосн", "pinus", "picea", "abies"];
const BUSH: &[&str] = &["bush", "busch", "strauch", "shrub", "hedge", "hecke", "куст"];

/// Words in a file's name that make it no tree whatever folder it lies in (a folder named
/// for a wood holds its houses too; "Baumarkt" has "baum" in it).
const NOT_TREE: &[&str] = &[
    "haus", "house", "markt", "market", "shop", "laden", "station", "sign", "schild", "kiosk", "garage", "halle", "zaun", "fence", "lamp", "laterne", "bench", "bank", "wall", "mauer", "kuebel", "kübel", "planter", "flowerpot", "blumenkasten", "potted", "pot_", "topf", "dach", "roof", "build", "gebaeude", "gebäude", "дом", "здан", "забор",
    // (an arbor is a garden plot with its shed and hedges, a "Laube"; a six-pack is six of them)
    "arbor_", "arbors", "laube", "garten", "garden", "allotment", "sixpack", "parzelle", "дача", "сад_",
];

/// Whether a model taken for a tree by its name is one: a `[tree]` billboard is; a mesh is when
/// its file's own name has no word of something else in it, and it is not a block wider than
/// it is tall (a house in a folder of trees).
fn plant_shaped(rel: &str, billboard: bool, (w, d, h): (f64, f64, f64)) -> bool {
    if billboard {
        return true;
    }
    let file = rel.rsplit(['\\', '/']).next().unwrap_or(rel);
    if has(file, NOT_TREE) {
        return false;
    }
    !(h >= 4.0 && w.max(d) > h * 1.15)
}

fn has(name: &str, words: &[&str]) -> bool {
    let l = name.to_lowercase();
    words.iter().any(|w| l.contains(w))
}

/// The objects of the library that may be buildings and trees (their models not read yet).
pub fn candidates(lib: &Library) -> (Vec<String>, Vec<String>) {
    let mut b = Vec::new();
    let mut t = Vec::new();
    // (openMapper's own objects are not a catalogue: buildings it made for other maps, junctions)
    // (nor the copies it scaled for them, `name_scaled_…`: one kind many times over, they would
    // crowd the others out of the few hundred kept)
    for a in lib.assets.iter().filter(|a| a.kind == Kind::Object && !a.rel.to_ascii_lowercase().starts_with("sceneryobjects\\openmapper\\") && !a.rel.to_ascii_lowercase().contains("_scaled_")) {
        if a.category == Category::Trees || (has(&a.rel, &["tree", "baum", "plant", "дерев", "bush", "busch", "strauch"]) && a.category == Category::Objects) {
            t.push(a.rel.clone());
        } else if a.category == Category::Objects && has(&format!("{} {}", a.dir, a.name), BUILDING_WORDS) && !has(&a.rel, NOT_BUILDING) {
            b.push(a.rel.clone());
        }
    }
    // (a huge installation: the generator keeps to a few hundred of each, taken evenly through
    // the folders, not the first folders' only)
    (spread(b, 600), spread(t, 200))
}

/// At most `n` of `v`, sorted, taken evenly through it.
fn spread(mut v: Vec<String>, n: usize) -> Vec<String> {
    v.sort_unstable();
    if v.len() <= n {
        return v;
    }
    let len = v.len();
    (0..n).map(|k| v[k * len / n].clone()).collect()
}

/// Reads the catalogue a frame at a time (the models load on the assets' threads).
#[derive(Default)]
pub struct Reader {
    buildings: Vec<String>,
    trees: Vec<String>,
    props: Vec<(super::furniture::Prop, String)>,
    pub cat: Catalogue,
    pub total: usize,
    started: bool,
}

impl Reader {
    pub fn start(&mut self, lib: &Library, omsi: &std::path::Path) {
        let (b, t) = candidates(lib);
        self.props = prop_candidates(lib);
        self.total = b.len() + t.len() + self.props.len();
        self.buildings = b;
        self.trees = t;
        self.cat = Catalogue::default();
        self.cat.bus_stop = lib.find("Sceneryobjects\\Generic\\bus_stop.sco").map(|a| a.rel.clone()).or_else(|| lib.assets.iter().find(|a| a.is_bus_stop).map(|a| a.rel.clone()));
        self.cat.tram_stop = lib.assets.iter().find(|a| a.is_bus_stop && has(&a.rel, &["tram", "strab", "strassenbahn"])).map(|a| a.rel.clone()).or_else(|| self.cat.bus_stop.clone());
        let (tram, rail) = track_types(lib);
        self.cat.tram_track = tram;
        self.cat.rail_track = rail;
        self.cat.asphalt = crate::junction::asphalt_texture(omsi);
        self.cat.paving = find_texture(omsi, &["gehweg", "pavement", "sidewalk", "pflaster", "footpath", "bstein", "trottoir"]);
        let deco = |words: &[&str]| -> Option<String> {
            let mut v: Vec<&str> = lib.assets.iter().filter(|a| a.kind == Kind::Spline && a.category == Category::Decoration && has(&format!("{} {}", a.dir, a.name), words)).map(|a| a.rel.as_str()).collect();
            v.sort_unstable();
            v.first().map(|r| r.to_string())
        };
        self.cat.fence = deco(super::furniture::Barrier::Fence.words());
        self.cat.wall = deco(super::furniture::Barrier::Wall.words());
        self.cat.grounds = super::ground::Ground::ALL.iter().filter_map(|g| ground_texture(omsi, g.words()).map(|t| (*g, t))).collect();
        self.started = true;
    }

    pub fn started(&self) -> bool {
        self.started
    }

    /// How many are left to read.
    pub fn left(&self) -> usize {
        self.buildings.len() + self.trees.len() + self.props.len()
    }

    /// Read what has loaded; true when everything is read.
    pub fn poll(&mut self, assets: &mut Assets) -> bool {
        assets.poll();
        let cat = &mut self.cat;
        self.buildings.retain(|rel| match assets.object(rel) {
            Some(m) => {
                let (w, d, h) = ((m.hi.x - m.lo.x) as f64, (m.hi.y - m.lo.y) as f64, (m.hi.z - m.lo.z) as f64);
                if m.tree.is_none() && !m.is_tree && !m.technical && w > 3.0 && d > 3.0 && h > 2.5 {
                    cat.buildings.push(BuildingModel { rel: rel.clone(), size: (w, d, h), centre: DVec2::new(((m.lo.x + m.hi.x) * 0.5) as f64, ((m.lo.y + m.hi.y) * 0.5) as f64) });
                }
                false
            }
            None => !assets.object_failed(rel),
        });
        self.trees.retain(|rel| match assets.object(rel) {
            Some(m) => {
                let h = m.tree.as_ref().map(|t| t.2 as f64).unwrap_or((m.hi.z - m.lo.z) as f64);
                let (w, d) = ((m.hi.x - m.lo.x) as f64, (m.hi.y - m.lo.y) as f64);
                if (m.tree.is_some() || m.is_tree) && h > 0.3 && plant_shaped(rel, m.tree.is_some(), (w, d, h)) {
                    cat.trees.push(TreeModel { rel: rel.clone(), height: h, conifer: has(rel, CONIFER), bush: has(rel, BUSH) || h < 2.5 });
                }
                false
            }
            None => !assets.object_failed(rel),
        });
        self.props.retain(|(kind, rel)| match assets.object(rel) {
            Some(m) => {
                let size = ((m.hi.x - m.lo.x) as f64, (m.hi.y - m.lo.y) as f64, (m.hi.z - m.lo.z) as f64);
                if !m.technical && kind.fits(size) {
                    cat.props.push((*kind, rel.clone()));
                }
                false
            }
            None => !assets.object_failed(rel),
        });
        if self.buildings.is_empty() && self.trees.is_empty() && self.props.is_empty() {
            // (the same order every time, whatever order they loaded in: the same plan)
            cat.buildings.sort_by(|a, b| a.rel.cmp(&b.rel));
            cat.trees.sort_by(|a, b| a.rel.cmp(&b.rel));
            // (one model copied into many folders is one kind of tree: counted once, so the
            // choice among kinds is not one kind many times over)
            let mut seen = std::collections::HashSet::new();
            cat.trees.retain(|t| seen.insert(t.rel.rsplit(['\\', '/']).next().unwrap_or(&t.rel).to_lowercase()));
            cat.props.sort();
            return true;
        }
        false
    }
}

/// The objects of the library that may be street furniture, by their names (their sizes are
/// checked once they are read).
pub fn prop_candidates(lib: &Library) -> Vec<(super::furniture::Prop, String)> {
    let mut v = Vec::new();
    for a in lib.assets.iter().filter(|a| a.kind == Kind::Object && a.category == Category::Objects && !a.rel.to_ascii_lowercase().starts_with("sceneryobjects\\openmapper\\")) {
        let name = format!("{} {}", a.dir, a.name);
        if let Some(k) = super::furniture::Prop::ALL.iter().find(|k| has(&name, k.words())) {
            v.push((*k, a.rel.clone()));
        }
    }
    v.sort();
    // (a few of each kind are enough)
    let mut count: std::collections::HashMap<super::furniture::Prop, usize> = Default::default();
    v.retain(|(k, _)| {
        let c = count.entry(*k).or_default();
        *c += 1;
        *c <= 6
    });
    v
}

/// A ground texture of the installation's `Texture` folder whose name has one of the words,
/// as a map names it (`Texture\...`).
fn ground_texture(omsi: &std::path::Path, words: &[&str]) -> Option<String> {
    let dir = std::fs::read_dir(omsi).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case("texture")).unwrap_or(false))?;
    let mut v: Vec<String> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|f| {
            let l = f.to_lowercase();
            [".bmp", ".dds", ".jpg", ".png", ".tga"].iter().any(|x| l.ends_with(x)) && has(f, words) && !["night", "_nm", "normal", "spec", "mask", "alpha"].iter().any(|w| l.contains(w))
        })
        .collect();
    v.sort();
    v.into_iter().next().map(|f| format!("Texture\\{f}"))
}

const TRAM: &[&str] = &["tram", "strab", "strassenbahn", "straßenbahn", "трам"];

/// The track splines for tram lines and for railways (a tram track by its name, a railway one
/// any other; each the other's stand-in when there is only one kind).
pub fn track_types(lib: &Library) -> (Option<String>, Option<String>) {
    let mut v: Vec<&str> = lib.assets.iter().filter(|a| a.kind == Kind::Spline && a.category == Category::Tracks).map(|a| a.rel.as_str()).collect();
    v.sort_unstable();
    let tram = v.iter().find(|r| has(r, TRAM)).map(|r| r.to_string());
    let rail = v.iter().find(|r| !has(r, TRAM)).map(|r| r.to_string());
    (tram.clone().or_else(|| rail.clone()), rail.or(tram))
}

/// A texture of the installation's `Texture` folder whose name has one of the words.
fn find_texture(omsi: &std::path::Path, words: &[&str]) -> Option<PathBuf> {
    let dir = std::fs::read_dir(omsi).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case("texture")).unwrap_or(false))?;
    let mut v: Vec<PathBuf> = std::fs::read_dir(&dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_file() && has(&p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default(), words)).collect();
    v.sort();
    v.into_iter().next()
}

impl Catalogue {
    /// The tree model nearest in height (and kind) to what is wanted, and the scale it is put
    /// at; `pick` (0..1) chooses among those about as near.
    pub fn tree_for(&self, height: f64, conifer: Option<bool>, bush: bool, pick: f64) -> Option<(&TreeModel, f64)> {
        let fits = |t: &&TreeModel| t.bush == bush && conifer.map_or(true, |c| t.conifer == c);
        let pool: Vec<&TreeModel> = {
            let v: Vec<&TreeModel> = self.trees.iter().filter(fits).collect();
            if v.is_empty() { self.trees.iter().filter(|t| t.bush == bush).collect() } else { v }
        };
        let pool = if pool.is_empty() { self.trees.iter().collect() } else { pool };
        // (any of those that can be scaled to the height asked without looking stretched: up
        // to half again or two thirds of it, the nearer the likelier; so a wood is of many kinds,
        // not of the one model nearest each height)
        let err = |t: &TreeModel| (t.height.max(0.1) / height.max(0.1)).ln().abs();
        let best = pool.iter().map(|t| err(t)).fold(f64::MAX, f64::min);
        let near: Vec<(&&TreeModel, f64)> = pool.iter().filter(|t| err(t) <= (best + 0.15).max(0.45)).map(|t| (t, 1.0 / (0.35 + err(t)))).collect();
        let total: f64 = near.iter().map(|x| x.1).sum();
        let mut at = pick.clamp(0.0, 0.999_999) * total;
        let t = near.iter().find(|x| {
            at -= x.1;
            at < 0.0
        }).or(near.last())?.0;
        let scale = (height / t.height.max(0.1)).clamp(0.6, 1.6);
        Some((t, scale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_big_library_is_kept_to_a_few_taken_evenly() {
        let v: Vec<String> = (0..1000).map(|k| format!("{k:04}")).collect();
        let got = spread(v, 200);
        assert_eq!(got.len(), 200);
        assert_eq!((got[0].as_str(), got[199].as_str()), ("0000", "0995"));
    }

    #[test]
    fn a_garden_plot_or_a_house_is_no_tree() {
        assert!(!plant_shaped("Sceneryobjects\\Trees_MC\\arbor_1.sco", false, (8.0, 9.0, 8.0)));
        assert!(!plant_shaped("Sceneryobjects\\X\\Gartenhaus.sco", false, (3.0, 3.0, 3.0)));
        assert!(plant_shaped("Sceneryobjects\\Trees_MC\\tree_medium_01.sco", false, (6.0, 6.0, 9.0)));
    }

    #[test]
    fn trees_are_chosen_by_height_and_kind() {
        let t = |rel: &str, h: f64, conifer: bool| TreeModel { rel: rel.into(), height: h, conifer, bush: h < 2.5 };
        let c = Catalogue { trees: vec![t("oak", 15.0, false), t("birch", 8.0, false), t("fir", 18.0, true), t("bush", 1.5, false)], ..Default::default() };
        assert_eq!(c.tree_for(9.0, Some(false), false, 0.0).unwrap().0.rel, "birch");
        assert_eq!(c.tree_for(16.0, Some(true), false, 0.0).unwrap().0.rel, "fir");
        assert_eq!(c.tree_for(1.0, None, true, 0.0).unwrap().0.rel, "bush");
        let (_, s) = c.tree_for(30.0, Some(true), false, 0.0).unwrap();
        assert!((s - 1.6).abs() < 1e-9, "scaled at most 1.6");
    }
}
