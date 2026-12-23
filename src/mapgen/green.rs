//! Vegetation: the trees and bushes of the map. With LiDAR the canopy gives the trees
//! themselves (each crown's top a tree of that height, anywhere outside buildings, roads and
//! water: street trees nobody mapped too); OSM's woods, parks, scrub, tree rows and single trees
//! fill in where the scan does not reach, at the densities their kinds usually have.

use std::collections::HashMap;

use glam::DVec2;

use super::buildings::{chance, inside};
use super::catalogue::Catalogue;
use super::{Evidence, Options};

#[derive(Clone, Debug)]
pub struct TreePlan {
    pub at: DVec2,
    pub rel: String,
    pub scale: f64,
    pub heading: f64,
}

/// What no tree may stand in.
pub struct Keep<'a> {
    /// Road and track corridors: (axis, half width).
    pub corridors: &'a [(Vec<DVec2>, f64)],
    pub buildings: &'a [Vec<DVec2>],
    pub water: &'a [Vec<DVec2>],
    /// Paved areas the corridors do not cover (junctions).
    pub paved: &'a [Vec<DVec2>],
}

/// Polygons and lines looked up by 25 m cells.
struct Index {
    polys: HashMap<(i64, i64), Vec<usize>>,
    segs: HashMap<(i64, i64), Vec<(DVec2, DVec2, f64)>>,
}

const CELL: f64 = 25.0;

/// No tree's trunk nearer a corridor's edge (a street's outer edge, a path's, a track's) than
/// this (m): woods and parks keep a mown strip along their roads, so no crown hangs over the
/// roadway. Bushes, and trees by a path, keep half of it.
const ROAD_CLEAR: f64 = 3.0;

/// A corridor no wider than twice this is a path (its trees may stand nearer it).
const PATH_HALF: f64 = 2.0;

/// No tree's trunk nearer a building's wall than this (m): its crown would stand in the wall.
/// Bushes keep a little less.
pub const WALL_CLEAR: f64 = 3.0;
const BUSH_WALL_CLEAR: f64 = 0.8;

fn cell(p: DVec2) -> (i64, i64) {
    ((p.x / CELL).floor() as i64, (p.y / CELL).floor() as i64)
}

impl Index {
    fn new(keep: &Keep, polys: &[&Vec<DVec2>]) -> Index {
        let mut ix = Index { polys: HashMap::new(), segs: HashMap::new() };
        for (i, p) in polys.iter().enumerate() {
            let (lo, hi) = p.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), q| (a.min(*q), b.max(*q)));
            // (grown by a crown's reach: a tree by a wall or a junction is looked at too)
            let (lo, hi) = (lo - DVec2::splat(WALL_CLEAR.max(ROAD_CLEAR)), hi + DVec2::splat(WALL_CLEAR.max(ROAD_CLEAR)));
            let (a, b) = (cell(lo), cell(hi));
            for x in a.0..=b.0 {
                for y in a.1..=b.1 {
                    ix.polys.entry((x, y)).or_default().push(i);
                }
            }
        }
        for (axis, half) in keep.corridors {
            for w in axis.windows(2) {
                let r = half + ROAD_CLEAR;
                let (lo, hi) = (w[0].min(w[1]) - DVec2::splat(r), w[0].max(w[1]) + DVec2::splat(r));
                let (a, b) = (cell(lo), cell(hi));
                for x in a.0..=b.0 {
                    for y in a.1..=b.1 {
                        ix.segs.entry((x, y)).or_default().push((w[0], w[1], *half));
                    }
                }
            }
        }
        ix
    }

    /// Whether `p` is clear of the corridors and inside none of `polys`, at least `wall` from
    /// the edge of the first `walls` of them (the buildings: a crown does not reach through a
    /// wall) and `road` from those from `paved` on (the junctions, as from a street).
    fn free(&self, p: DVec2, polys: &[&Vec<DVec2>], walls: usize, wall: f64, paved: usize, road: f64) -> bool {
        let c = cell(p);
        if self.segs.get(&c).into_iter().flatten().any(|(a, b, half)| crate::roads::dist_to_segment(p, *a, *b) < half + if *half > PATH_HALF { road } else { road * 0.5 }) {
            return false;
        }
        !self.polys.get(&c).into_iter().flatten().any(|i| {
            let poly = polys[*i];
            let clear = if *i < walls { wall } else if *i >= paved { road } else { 0.0 };
            inside(poly, p) || (clear > 0.0 && (0..poly.len()).any(|k| crate::roads::dist_to_segment(p, poly[k], poly[(k + 1) % poly.len()]) < clear))
        })
    }
}

/// What an OSM area grows: (trees a hectare, bushes a hectare, conifers? None: mixed).
fn growth(tags: &dyn Fn(&str) -> String, forest: f64) -> Option<(f64, f64, Option<bool>)> {
    let leaf = match tags("leaf_type").as_str() {
        "needleleaved" => Some(true),
        "broadleaved" => Some(false),
        _ => None,
    };
    let landuse = tags("landuse");
    let natural = tags("natural");
    let leisure = tags("leisure");
    Some(match (landuse.as_str(), natural.as_str(), leisure.as_str()) {
        ("forest", _, _) | (_, "wood", _) => (forest, forest * 0.15, leaf),
        (_, "scrub", _) | (_, "heath", _) => (forest * 0.05, forest * 0.6, leaf),
        ("orchard", _, _) => (forest * 0.4, 0.0, Some(false)),
        (_, _, "park") | (_, _, "garden") | ("cemetery", _, _) | ("recreation_ground", _, _) | ("village_green", _, _) => (forest * 0.12, forest * 0.06, leaf),
        ("grass", _, _) | ("meadow", _, _) | (_, "grassland", _) => (forest * 0.01, forest * 0.01, leaf),
        // (the yards between houses: a tree here and there, as estates have them; see `plan`)
        ("residential", _, _) => (forest * 0.03, forest * 0.01, Some(false)),
        _ => return None,
    })
}

/// The trees of the plan.
pub fn plan(ev: &Evidence, opt: &Options, cat: &Catalogue, keep: &Keep) -> Vec<TreePlan> {
    if cat.trees.is_empty() {
        return Vec::new();
    }
    let blocked: Vec<&Vec<DVec2>> = keep.buildings.iter().chain(keep.water.iter()).chain(keep.paved.iter()).collect();
    let ix = Index::new(keep, &blocked);
    let mut out: Vec<TreePlan> = Vec::new();
    // (no two closer than this: trees already put, in 4 m cells)
    let mut taken: HashMap<(i64, i64), Vec<DVec2>> = HashMap::new();
    // (`mix`: the kinds a wood, park or row is of, as a part of the catalogue's choice and how
    // much of it: each wood its own few kinds, a row one; None: any)
    let mut put = |out: &mut Vec<TreePlan>, at: DVec2, h: f64, conifer: Option<bool>, bush: bool, id: u64, mix: Option<(f64, f64)>| {
        // (a small tree keeps less room from a wall than a tall one)
        let wall = if bush { BUSH_WALL_CLEAR } else { (h * 0.25).clamp(1.5, WALL_CLEAR) };
        let road = if bush { ROAD_CLEAR * 0.5 } else { ROAD_CLEAR };
        if !ev.inside(at) || !ix.free(at, &blocked, keep.buildings.len(), wall, keep.buildings.len() + keep.water.len(), road) {
            return;
        }
        let gap = if bush { 1.2 } else { (h * 0.2).clamp(2.0, 5.0) };
        let c = ((at.x / 4.0).floor() as i64, (at.y / 4.0).floor() as i64);
        for dx in -2..=2 {
            for dy in -2..=2 {
                if taken.get(&(c.0 + dx, c.1 + dy)).into_iter().flatten().any(|q| (*q - at).length() < gap) {
                    return;
                }
            }
        }
        let pick = match mix {
            Some((from, part)) => (from + part * chance(id as i64, opt.seed, 7)).fract(),
            None => chance(id as i64, opt.seed, 7),
        };
        // (no two trees of a kind quite the same size)
        let h = h * (0.9 + 0.2 * chance(id as i64, opt.seed, 9));
        let Some((m, scale)) = cat.tree_for(h, conifer, bush, pick) else { return };
        taken.entry(c).or_default().push(at);
        out.push(TreePlan { at, rel: m.rel.clone(), scale, heading: chance(id as i64, opt.seed, 11) * 360.0 });
    };
    // 1. LiDAR: each crown's top a tree
    let cover = ev.lidar.clone();
    let covered = |p: DVec2| cover.as_ref().is_some_and(|l| l.covers(p));
    if let Some(l) = ev.lidar.as_ref() {
        for (at, h) in crowns(l, ev.clip) {
            let id = ((at.x * 10.0) as i64 as u64).wrapping_mul(31) ^ (at.y * 10.0) as i64 as u64;
            put(&mut out, at, h, None, h < 2.5, id, None);
        }
    }
    // 2. OSM single trees and rows, where the scan does not reach
    for p in ev.osm.points.iter().filter(|p| p.tag("natural") == "tree") {
        let at = ev.world(p.at);
        if covered(at) {
            continue;
        }
        let h = p.tags.get("height").and_then(|h| h.trim_end_matches('m').trim().parse::<f64>().ok()).unwrap_or(12.0);
        put(&mut out, at, h, match p.tag("leaf_type") { "needleleaved" => Some(true), "broadleaved" => Some(false), _ => None }, false, p.id as u64, None);
    }
    for w in ev.osm.ways.iter().filter(|w| w.tag("natural") == "tree_row" || w.tag("barrier") == "hedge") {
        let hedge = w.tag("barrier") == "hedge";
        let line: Vec<DVec2> = w.pts.iter().map(|p| ev.world(*p)).collect();
        let step = if hedge { 1.5 } else { 8.0 };
        for (i, (at, _)) in crate::scatter::line::along(&line, step).into_iter().enumerate() {
            if covered(at) && !hedge {
                continue;
            }
            put(&mut out, at, if hedge { 1.6 } else { 11.0 }, None, hedge, (w.id as u64).wrapping_mul(1000).wrapping_add(i as u64), Some((chance(w.id, opt.seed, 31), if hedge { 0.04 } else { 0.65 })));
        }
    }
    // 3. OSM areas sown by their kind (where the scan does not reach). A residential area is
    // sown only where its own trees are not mapped, and not on what is used otherwise inside
    // it (car parks, pitches, playgrounds, yards of other uses).
    let mapped: Vec<DVec2> = ev.osm.points.iter().filter(|p| p.tag("natural") == "tree").map(|p| ev.world(p.at)).collect();
    let bare: Vec<Vec<DVec2>> = ev
        .osm
        .areas
        .iter()
        .filter(|a| {
            matches!(a.tag("amenity"), "parking" | "school" | "kindergarten" | "fuel")
                || matches!(a.tag("leisure"), "pitch" | "playground" | "track" | "stadium" | "sports_centre")
                || matches!(a.tag("landuse"), "garages" | "construction" | "industrial" | "commercial" | "retail" | "railway")
                || matches!(a.tag("highway"), "pedestrian" | "service")
        })
        .flat_map(|a| a.outer.iter().map(|r| r.iter().map(|p| ev.world(*p)).collect::<Vec<DVec2>>()))
        .filter(|r| r.len() >= 3)
        .collect();
    for a in &ev.osm.areas {
        let tag = |k: &str| a.tag(k).to_string();
        let Some((trees, bushes, conifer)) = growth(&tag, opt.forest_density) else { continue };
        let yard = a.tag("landuse") == "residential";
        let holes: Vec<Vec<DVec2>> = a.inner.iter().map(|r| r.iter().map(|p| ev.world(*p)).collect()).collect();
        for ring in &a.outer {
            let poly: Vec<DVec2> = ring.iter().map(|p| ev.world(*p)).collect();
            // (a residential area whose trees the map has, a couple a hectare: they stand)
            if yard {
                let ha = super::buildings::area(&poly).abs() / 10_000.0;
                let own = mapped.iter().filter(|q| inside(&poly, **q)).count() as f64;
                if own >= 2.0 * ha.max(0.25) {
                    continue;
                }
            }
            for (k, per_ha, bush) in [(0u64, trees, false), (1, bushes, true)] {
                if per_ha <= 0.0 {
                    continue;
                }
                let spacing = (10_000.0 / per_ha).sqrt();
                for (i, at) in sow(&poly, spacing, ev.clip, (a.id as u64).wrapping_mul(2).wrapping_add(k), opt.seed).into_iter().enumerate() {
                    if covered(at) || holes.iter().any(|h| inside(h, at)) || (yard && bare.iter().any(|b| inside(b, at))) {
                        continue;
                    }
                    let id = (a.id as u64).wrapping_mul(7919).wrapping_add((i as u64).wrapping_mul(2).wrapping_add(k));
                    let h = if bush { 1.0 + chance(id as i64, opt.seed, 3) * 1.5 } else { 9.0 + chance(id as i64, opt.seed, 3) * 12.0 };
                    put(&mut out, at, h, conifer, bush, id, Some((chance(a.id, opt.seed, 31 + k), 0.9)));
                }
            }
        }
    }
    // 4. the yards of blocks of flats: a few trees round each (an estate's lawns are planted),
    // where the map has no trees of its own near it and the land is used for nothing else
    let res = |a: &super::osm::Area| matches!(a.tag("building"), "apartments" | "residential" | "dormitory");
    for a in ev.osm.areas.iter().filter(|a| res(a)) {
        for ring in &a.outer {
            let poly: Vec<DVec2> = ring.iter().map(|p| ev.world(*p)).collect();
            if poly.len() < 3 || super::buildings::area(&poly).abs() < 300.0 {
                continue;
            }
            let (lo, hi) = poly.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), q| (a.min(*q), b.max(*q)));
            let (lo, hi) = (lo - DVec2::splat(YARD), hi + DVec2::splat(YARD));
            if mapped.iter().any(|q| q.cmpge(lo).all() && q.cmple(hi).all()) {
                continue;
            }
            let rect = vec![lo, DVec2::new(hi.x, lo.y), hi, DVec2::new(lo.x, hi.y)];
            let spacing = (10_000.0 / YARD_TREES).sqrt();
            for (i, at) in sow(&rect, spacing, ev.clip, (a.id as u64).wrapping_mul(2).wrapping_add(5), opt.seed).into_iter().enumerate() {
                let d = edge_dist(&poly, at);
                if inside(&poly, at) || d > YARD || covered(at) || bare.iter().any(|b| inside(b, at)) {
                    continue;
                }
                let id = (a.id as u64).wrapping_mul(6007).wrapping_add(i as u64);
                let h = 8.0 + chance(id as i64, opt.seed, 3) * 10.0;
                put(&mut out, at, h, Some(false), false, id, Some((chance(a.id, opt.seed, 37), 0.7)));
            }
        }
    }
    out
}

/// How far round a block of flats its yard's trees stand (m), and how many a hectare.
const YARD: f64 = 28.0;
const YARD_TREES: f64 = 14.0;

fn edge_dist(poly: &[DVec2], p: DVec2) -> f64 {
    (0..poly.len()).map(|k| crate::roads::dist_to_segment(p, poly[k], poly[(k + 1) % poly.len()])).fold(f64::MAX, f64::min)
}

/// Points over a polygon (clipped to the area), about `spacing` apart, jittered (a grid
/// shaken: even, but no rows).
pub fn sow(poly: &[DVec2], spacing: f64, clip: (DVec2, DVec2), salt: u64, seed: u64) -> Vec<DVec2> {
    let (lo, hi) = poly.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), q| (a.min(*q), b.max(*q)));
    let (lo, hi) = (lo.max(clip.0), hi.min(clip.1));
    if lo.x >= hi.x || lo.y >= hi.y || spacing <= 0.5 {
        return Vec::new();
    }
    // (a huge wood: at most a quarter of a million points)
    let n = ((hi.x - lo.x) / spacing) * ((hi.y - lo.y) / spacing);
    let spacing = if n > 250_000.0 { spacing * (n / 250_000.0).sqrt() } else { spacing };
    let mut out = Vec::new();
    let (mut i, mut y) = (0u64, lo.y + spacing * 0.5);
    while y < hi.y {
        let mut x = lo.x + spacing * 0.5;
        while x < hi.x {
            i += 1;
            let id = (salt.wrapping_mul(0x2545_F491_4F6C_DD1D) ^ i) as i64;
            let p = DVec2::new(x + (chance(id, seed, 21) - 0.5) * spacing * 0.9, y + (chance(id, seed, 22) - 0.5) * spacing * 0.9);
            if inside(poly, p) {
                out.push(p);
            }
            x += spacing;
        }
        y += spacing;
    }
    out
}

/// The tops of the crowns on a LiDAR surface: cells standing 2–45 m above the ground that are
/// vegetation (classes 3–5, or unclassified and not a building's flat roof), each the highest
/// within a radius that grows with its height. (position, height)
pub fn crowns(l: &crate::lidar::surface::Surface, clip: (DVec2, DVec2)) -> Vec<(DVec2, f64)> {
    let lo = l.origin.max(clip.0);
    let hi = l.far().min(clip.1);
    if lo.x >= hi.x || lo.y >= hi.y {
        return Vec::new();
    }
    // (a grid of 1.5 m: a crown is a few cells)
    let step = l.cell.max(1.5);
    let (nx, ny) = (((hi.x - lo.x) / step) as usize, ((hi.y - lo.y) / step) as usize);
    let mut hgt = vec![0f32; nx * ny];
    for j in 0..ny {
        for i in 0..nx {
            let p = lo + DVec2::new((i as f64 + 0.5) * step, (j as f64 + 0.5) * step);
            let h = l.height_above_ground_at(p).unwrap_or(0.0);
            let class = l.class_at(p).unwrap_or(1);
            let veg = matches!(class, 3..=5) || (class <= 1 && h > 2.0);
            if veg && (2.0..45.0).contains(&h) {
                hgt[j * nx + i] = h;
            }
        }
    }
    let mut out = Vec::new();
    for j in 0..ny {
        for i in 0..nx {
            let h = hgt[j * nx + i];
            if h <= 0.0 {
                continue;
            }
            let r = ((h as f64 * 0.12).clamp(1.5, 5.0) / step).ceil() as i64;
            let mut top = true;
            'n: for dj in -r..=r {
                for di in -r..=r {
                    if (di == 0 && dj == 0) || di * di + dj * dj > r * r {
                        continue;
                    }
                    let (x, y) = (i as i64 + di, j as i64 + dj);
                    if x < 0 || y < 0 || x >= nx as i64 || y >= ny as i64 {
                        continue;
                    }
                    let o = hgt[y as usize * nx + x as usize];
                    // (ties: the first in reading order wins)
                    if o > h || (o == h && (dj < 0 || (dj == 0 && di < 0))) {
                        top = false;
                        break 'n;
                    }
                }
            }
            if top {
                out.push((lo + DVec2::new((i as f64 + 0.5) * step, (j as f64 + 0.5) * step), h as f64));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sowing_fills_a_polygon_evenly_and_the_same_each_time() {
        let sq = vec![DVec2::new(0.0, 0.0), DVec2::new(100.0, 0.0), DVec2::new(100.0, 100.0), DVec2::new(0.0, 100.0)];
        let clip = (DVec2::splat(-1e6), DVec2::splat(1e6));
        let a = sow(&sq, 10.0, clip, 1, 1);
        assert!((90..=110).contains(&a.len()), "{}", a.len());
        assert_eq!(a, sow(&sq, 10.0, clip, 1, 1));
        assert!(a.iter().all(|p| inside(&sq, *p)));
    }
}
