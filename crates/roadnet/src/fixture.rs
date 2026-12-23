//! Real OSM extracts for tests and tools: an `.osm` XML file (the OSM API's `map` answer, or
//! an export) read into an [`Input`], projected on a local plane round its middle (the clip:
//! the middle square of `half` metres each way).
//!
//! The extracts are not in the repository (several MB each). They live in `crates/roadnet/fixtures/` (ignored by git), or
//! `ROADNET_OSM` names another folder that has them (`moscow.osm`, `spandau.osm`, `mkad.osm`, …); tests that need one are
//! skipped when it is not there.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::geom::{Bbox, V2};
use crate::input::{Input, Point, Region, Tags, Way};

/// The folder of the extracts, if there is one.
pub fn dir() -> Option<PathBuf> {
    let d = std::env::var_os("ROADNET_OSM").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures"));
    d.is_dir().then_some(d)
}

/// One extract by name (`"moscow"`), clipped to the middle square of `half` metres each way.
pub fn load(name: &str, half: f64) -> Option<Input> {
    let p = dir()?.join(format!("{name}.osm"));
    p.exists().then(|| read(&p, half).ok()).flatten()
}

/// The names of the extracts there are.
pub fn names() -> Vec<String> {
    let Some(d) = dir() else { return Vec::new() };
    let mut v: Vec<String> = std::fs::read_dir(d)
        .map(|r| r.filter_map(|e| e.ok()).filter_map(|e| e.path().file_name().map(|f| f.to_string_lossy().to_string())).filter(|n| n.ends_with(".osm")).map(|n| n.trim_end_matches(".osm").to_string()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// An `.osm` file read; its middle is the origin; the clip is the middle square of `half`
/// metres each way.
pub fn read(path: &Path, half: f64) -> Result<Input, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let doc = roxmltree::Document::parse(&text).map_err(|e| e.to_string())?;
    let root = doc.root_element();
    let mut ll: HashMap<i64, (f64, f64)> = HashMap::new();
    let mut tagged: Vec<(i64, (f64, f64), Tags)> = Vec::new();
    let tags_of = |n: roxmltree::Node| -> Tags { n.children().filter(|c| c.has_tag_name("tag")).filter_map(|c| Some((c.attribute("k")?.to_string(), c.attribute("v")?.to_string()))).collect() };
    let (mut lat_sum, mut lon_sum, mut count) = (0.0, 0.0, 0.0);
    let bounds = root.children().find(|c| c.has_tag_name("bounds"));
    for n in root.children().filter(|c| c.has_tag_name("node")) {
        let (Some(id), Some(lat), Some(lon)) = (n.attribute("id").and_then(|v| v.parse().ok()), n.attribute("lat").and_then(|v| v.parse::<f64>().ok()), n.attribute("lon").and_then(|v| v.parse::<f64>().ok())) else { continue };
        ll.insert(id, (lat, lon));
        lat_sum += lat;
        lon_sum += lon;
        count += 1.0;
        let t = tags_of(n);
        if !t.is_empty() {
            tagged.push((id, (lat, lon), t));
        }
    }
    let (lat0, lon0) = match bounds {
        Some(b) => {
            let f = |k: &str| b.attribute(k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
            ((f("minlat") + f("maxlat")) * 0.5, (f("minlon") + f("maxlon")) * 0.5)
        }
        None if count > 0.0 => (lat_sum / count, lon_sum / count),
        None => (0.0, 0.0),
    };
    let k = 111_320.0;
    let kx = k * lat0.to_radians().cos();
    let world = |(lat, lon): (f64, f64)| V2::new((lon - lon0) * kx, (lat - lat0) * k);
    let mut input = Input { clip: Bbox { min: V2::splat(-half), max: V2::splat(half) }, region: Region::at(lat0, lon0), seed: 1, ..Default::default() };
    input.left_hand = input.region == Region::British;
    for w in root.children().filter(|c| c.has_tag_name("way")) {
        let Some(id) = w.attribute("id").and_then(|v| v.parse().ok()) else { continue };
        let nodes: Vec<i64> = w.children().filter(|c| c.has_tag_name("nd")).filter_map(|c| c.attribute("ref").and_then(|v| v.parse().ok())).collect();
        if nodes.iter().any(|n| !ll.contains_key(n)) {
            continue;
        }
        let pts = nodes.iter().map(|n| world(ll[n])).collect();
        input.ways.push(Way { id, nodes, pts, tags: tags_of(w) });
    }
    for (id, p, tags) in tagged {
        input.points.push(Point { id, at: world(p), tags });
    }
    Ok(input)
}
