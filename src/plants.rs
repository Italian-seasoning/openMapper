//! The plant brush: trees, bushes or any objects sown in a circle, no nearer to one another
//! than a spacing, each drawn from a palette and turned, sized and tilted as the brush's
//! options say (`crate::scatter`); and the brush that clears them.

use glam::DVec2;
use omsi_map::MapObject;

use crate::assets::Assets;
use crate::doc::{tile_of, tile_origin, Document, TileKey};
use crate::history::History;
use crate::scatter::ground::Ground;
use crate::scatter::{EraseScope, Options};

/// A small random source (xorshift): sowing needs no more.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed | 1)
    }

    /// 0..1
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Is this object one the brush sows or clears: a tree card, or one of the mix (at any size).
pub fn is_plant(assets: &mut Assets, file: &str, mix: &[String]) -> bool {
    crate::scatter::in_mix(file, mix) || assets.object(file).map(|m| m.tree.is_some()).unwrap_or(false)
}

/// The tiles a circle touches.
pub(crate) fn tiles_near(doc: &Document, c: DVec2, r: f64) -> Vec<TileKey> {
    let (a, b) = (tile_of(c - DVec2::splat(r)), tile_of(c + DVec2::splat(r)));
    let mut out = Vec::new();
    for x in a.0..=b.0 {
        for y in a.1..=b.1 {
            if doc.tiles.contains_key(&(x, y)) {
                out.push((x, y));
            }
        }
    }
    out
}

/// Where the plants near a circle stand (world, on the ground plane).
fn plants_near(doc: &Document, assets: &mut Assets, c: DVec2, r: f64, mix: &[String]) -> Vec<DVec2> {
    let mut out = Vec::new();
    for k in tiles_near(doc, c, r) {
        let org = tile_origin(k);
        for o in &doc.tiles[&k].tile.objects {
            let p = org + DVec2::new(o.pos[0], o.pos[1]);
            if (p - c).length() < r && is_plant(assets, &o.file, mix) {
                out.push(p);
            }
        }
    }
    out
}

/// What the brush sows with: the palette, how each item stands and where it may go, how far
/// apart, and the heading the items are turned about.
pub struct Sowing<'a> {
    pub mix: &'a [String],
    pub opts: &'a Options,
    pub spacing: f64,
    pub heading: f64,
}

/// An item put down, and the size it is to be made (1: as it is; another size is a copy of
/// its type, which the app makes: `Editor::apply_scales`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Put {
    pub tile: TileKey,
    pub id: i64,
    pub scale: f64,
}

/// One of the palette put at `p`, turned about `heading` and tilted as the options say (the
/// tile is touched for undo). None off the map or with nothing to put.
pub fn put(doc: &mut Document, hist: &mut History, s: &Sowing, p: DVec2, heading: f64, rng: &mut Rng) -> Option<Put> {
    let k = tile_of(p);
    if !doc.tiles.contains_key(&k) {
        return None;
    }
    let file = s.opts.pick(s.mix, rng)?.clone();
    let h = s.opts.random_heading(heading, rng);
    let rot = s.opts.rotation(h, &|q| doc.ground(q), p, rng);
    let scale = s.opts.random_scale(rng);
    hist.touch_tile(doc, k);
    hist.touch_global(doc);
    let id = doc.new_id();
    let org = tile_origin(k);
    let o = MapObject { file, id, pos: [p.x - org.x, p.y - org.y, 0.0], rot, ..Default::default() };
    let t = doc.tiles.get_mut(&k).unwrap();
    t.tile.objects.push(o);
    t.touch_content();
    Some(Put { tile: k, id, scale })
}

/// Sow for one tick of the held brush: up to `tries` random points in the circle, each kept
/// where the ground allows it and nothing of the mix stands within the spacing (wider, and
/// tried less often, out in the falloff: the edge of a stroke thins out). What was put.
#[allow(clippy::too_many_arguments)]
pub fn sow(doc: &mut Document, hist: &mut History, assets: &mut Assets, ground: &mut Ground, s: &Sowing, centre: DVec2, radius: f64, rng: &mut Rng, tries: usize) -> Vec<Put> {
    let mut out = Vec::new();
    if s.mix.is_empty() {
        return out;
    }
    ground.prepare(doc, Some(&mut *assets), s.opts, s.mix, centre, radius);
    let mut taken = plants_near(doc, assets, centre, radius + s.spacing * 2.0, s.mix);
    for _ in 0..tries {
        // (uniform over the disc)
        let a = rng.next() * std::f64::consts::TAU;
        let d = rng.next().sqrt() * radius;
        let p = centre + DVec2::new(a.cos(), a.sin()) * d;
        let w = s.opts.strength_at(d, radius);
        if rng.next() > w {
            continue;
        }
        let gap = s.spacing * (2.0 - w);
        if taken.iter().any(|q| (*q - p).length() < gap) {
            continue;
        }
        if !doc.tiles.contains_key(&tile_of(p)) || !ground.allows(doc, s.opts, p) {
            continue;
        }
        if let Some(x) = put(doc, hist, s, p, s.heading, rng) {
            taken.push(p);
            out.push(x);
        }
    }
    out
}

/// The objects of a tile the brush on Clear may take: the palette's, plants too, or every
/// one but those the map needs whole (start points, objects others hang on, objects with
/// traffic paths).
fn clearable(doc: &Document, assets: &mut Assets, k: TileKey, mix: &[String], scope: EraseScope) -> Vec<(i64, DVec2)> {
    let t = &doc.tiles[&k];
    let org = tile_origin(k);
    let mut out = Vec::new();
    for o in &t.tile.objects {
        let ok = match scope {
            EraseScope::Palette => crate::scatter::in_mix(&o.file, mix),
            EraseScope::Plants => is_plant(assets, &o.file, mix),
            EraseScope::Everything => {
                let held = doc.global.entry_points.iter().any(|e| e.object_id == o.id)
                    || t.tile.objects.iter().chain(&t.tile.attach_objects).any(|x| x.var_parent == Some(o.id) || x.parent_id == Some(o.id))
                    // (a model not read yet is waited for, and kept if it is still not read: it
                    // may be a stop or a car park whose paths cannot be seen yet. One whose file
                    // is missing has no paths in the game either)
                    || match assets.object_wait(&o.file, 2000) {
                        Some(m) => !m.paths.is_empty(),
                        None => !assets.object_failed(&o.file),
                    };
                !held
            }
        };
        if ok {
            out.push((o.id, org + DVec2::new(o.pos[0], o.pos[1])));
        }
    }
    out
}

fn remove(doc: &mut Document, hist: &mut History, k: TileKey, doomed: &[i64]) {
    if doomed.is_empty() {
        return;
    }
    hist.touch_tile(doc, k);
    let t = doc.tiles.get_mut(&k).unwrap();
    t.tile.objects.retain(|o| !doomed.contains(&o.id));
    t.touch_content();
}

/// Clear in a circle what the options' scope says: each one with the chance `chance` (1: at
/// once), less out in the falloff. Returns how many went.
#[allow(clippy::too_many_arguments)]
pub fn clear(doc: &mut Document, hist: &mut History, assets: &mut Assets, centre: DVec2, radius: f64, mix: &[String], opts: &Options, chance: f64, rng: &mut Rng) -> usize {
    let mut gone = 0;
    for k in tiles_near(doc, centre, radius) {
        let doomed: Vec<i64> = clearable(doc, assets, k, mix, opts.erase)
            .into_iter()
            .filter(|(_, p)| {
                let d = (*p - centre).length();
                d < radius && (chance >= 1.0 && opts.falloff <= 0.0 || rng.next() < chance * opts.strength_at(d, radius))
            })
            .map(|(id, _)| id)
            .collect();
        gone += doomed.len();
        remove(doc, hist, k, &doomed);
    }
    gone
}

/// The outline's middle and the radius round it that holds it all.
fn circle_round(poly: &[DVec2]) -> (DVec2, f64) {
    let (lo, hi) = poly.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    ((lo + hi) * 0.5, (hi - lo).length() * 0.5)
}

/// The plants already standing in an outline and round it (within `margin`).
pub fn plants_round(doc: &Document, assets: &mut Assets, poly: &[DVec2], margin: f64, mix: &[String]) -> Vec<DVec2> {
    let (c, r) = circle_round(poly);
    plants_near(doc, assets, c, r + margin, mix)
}

/// Where plants go to fill an outline: random points inside it, none nearer than `spacing`
/// to another or to one of `taken` (darts thrown over a grid of cells, so a wood of
/// thousands is quick); about as dense as the brush sows.
pub fn fill_spots(poly: &[DVec2], taken: &[DVec2], spacing: f64, rng: &mut Rng) -> Vec<DVec2> {
    if poly.len() < 3 || spacing <= 0.0 {
        return Vec::new();
    }
    let (lo, hi) = poly.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    let cell = |p: DVec2| ((p.x / spacing).floor() as i64, (p.y / spacing).floor() as i64);
    let mut grid: std::collections::HashMap<(i64, i64), Vec<DVec2>> = Default::default();
    for p in taken {
        grid.entry(cell(*p)).or_default().push(*p);
    }
    let area = (0..poly.len()).map(|i| poly[i].perp_dot(poly[(i + 1) % poly.len()])).sum::<f64>().abs() * 0.5;
    let tries = (area / (spacing * spacing) * 4.0).ceil() as usize;
    let mut out = Vec::new();
    for _ in 0..tries {
        let p = lo + (hi - lo) * DVec2::new(rng.next(), rng.next());
        if !crate::osm_green::inside(poly, p) {
            continue;
        }
        let (cx, cy) = cell(p);
        let near = (cx - 1..=cx + 1).any(|x| (cy - 1..=cy + 1).any(|y| grid.get(&(x, y)).map(|v| v.iter().any(|q| (*q - p).length() < spacing)).unwrap_or(false)));
        if near {
            continue;
        }
        grid.entry((cx, cy)).or_default().push(p);
        out.push(p);
    }
    out
}

/// Clear inside an outline what the scope says. Returns how many went.
pub fn clear_inside(doc: &mut Document, hist: &mut History, assets: &mut Assets, poly: &[DVec2], mix: &[String], scope: EraseScope) -> usize {
    let (c, r) = circle_round(poly);
    let mut gone = 0;
    for k in tiles_near(doc, c, r) {
        let doomed: Vec<i64> = clearable(doc, assets, k, mix, scope).into_iter().filter(|(_, p)| crate::osm_green::inside(poly, *p)).map(|(id, _)| id).collect();
        gone += doomed.len();
        remove(doc, hist, k, &doomed);
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::tests::flat_map;

    fn assets() -> Assets {
        Assets::new(std::env::temp_dir().join("openmapper-no-omsi"), std::env::temp_dir().join("openmapper-no-content"))
    }

    /// Sow `ticks` ticks of `tries` at `c` with these options; how many were put.
    fn sow_n(doc: &mut Document, hist: &mut History, a: &mut Assets, mix: &[String], opts: &Options, c: DVec2, r: f64, ticks: usize, tries: usize, rng: &mut Rng) -> Vec<Put> {
        let mut g = Ground::default();
        let s = Sowing { mix, opts, spacing: 6.0, heading: 0.0 };
        (0..ticks).flat_map(|_| sow(doc, hist, a, &mut g, &s, c, r, rng, tries)).collect()
    }

    fn hard() -> Options {
        Options { falloff: 0.0, ..Default::default() }
    }

    #[test]
    fn sown_plants_keep_their_spacing_and_clear_again() {
        let mut doc = flat_map(2);
        let mut hist = History::default();
        let mut a = assets();
        let mix = vec!["Sceneryobjects\\Trees\\a.sco".to_string(), "Sceneryobjects\\Trees\\b.sco".to_string()];
        let mut rng = Rng::new(7);
        hist.begin("sow");
        let n = sow_n(&mut doc, &mut hist, &mut a, &mix, &hard(), DVec2::new(300.0, 150.0), 40.0, 40, 30, &mut rng).len();
        hist.commit();
        assert!(n > 40, "{n}");
        // across the tile edge too, and never nearer than the spacing
        let pts = plants_near(&doc, &mut a, DVec2::new(300.0, 150.0), 50.0, &mix);
        assert_eq!(pts.len(), n);
        assert!(pts.iter().any(|p| p.x < 300.0) && pts.iter().any(|p| p.x > 300.0));
        for (i, p) in pts.iter().enumerate() {
            for q in &pts[i + 1..] {
                assert!((*p - *q).length() >= 6.0 - 1e-9);
            }
        }
        hist.begin("clear");
        let gone = clear(&mut doc, &mut hist, &mut a, DVec2::new(300.0, 150.0), 20.0, &mix, &hard(), 1.0, &mut rng);
        hist.commit();
        assert!(gone > 0 && gone < n);
        hist.undo(&mut doc);
        assert_eq!(plants_near(&doc, &mut a, DVec2::new(300.0, 150.0), 50.0, &mix).len(), n);
    }

    #[test]
    fn the_falloff_thins_the_edge_of_a_stroke() {
        let mut doc = flat_map(2);
        let mut hist = History::default();
        let mut a = assets();
        let mix = vec!["a.sco".to_string()];
        let soft = Options { falloff: 0.8, ..Default::default() };
        let c = DVec2::new(300.0, 150.0);
        hist.begin("sow");
        sow_n(&mut doc, &mut hist, &mut a, &mix, &soft, c, 60.0, 60, 200, &mut Rng::new(3));
        hist.commit();
        let pts = plants_near(&doc, &mut a, c, 61.0, &mix);
        // (the inner and the outer ring of equal area: the outer holds clearly fewer)
        let inner = pts.iter().filter(|p| (**p - c).length() < 60.0 / 2f64.sqrt()).count();
        let outer = pts.len() - inner;
        assert!((outer as f64) < inner as f64 * 0.75, "{inner} {outer}");
    }

    #[test]
    fn items_are_turned_sized_and_tilted_as_the_options_say() {
        let mut doc = flat_map(1);
        let mut hist = History::default();
        let mut a = assets();
        let mix = vec!["lamp.sco".to_string()];
        let opts = Options { turn: 10.0, scale_min: 0.8, scale_max: 1.2, tilt: 4.0, falloff: 0.0, ..Default::default() };
        let s = Sowing { mix: &mix, opts: &opts, spacing: 6.0, heading: 90.0 };
        let mut g = Ground::default();
        hist.begin("sow");
        let put = sow(&mut doc, &mut hist, &mut a, &mut g, &s, DVec2::new(150.0, 150.0), 30.0, &mut Rng::new(9), 100);
        hist.commit();
        assert!(put.len() > 5);
        assert!(put.iter().all(|p| (0.8 - 1e-9..=1.2 + 1e-9).contains(&p.scale)));
        assert!(put.iter().any(|p| (p.scale - 1.0).abs() > 0.05));
        for o in &doc.tiles[&(0, 0)].tile.objects {
            assert!((80.0..=100.0).contains(&o.rot[0]), "{:?}", o.rot);
            assert!(o.rot[1].abs() <= 4.0 && o.rot[2].abs() <= 4.0);
        }
    }

    #[test]
    fn the_eraser_takes_what_its_scope_says() {
        let mut doc = flat_map(1);
        let mut hist = History::default();
        let mut a = assets();
        let k = (0, 0);
        let org = tile_origin(k);
        let objs = [("mine.sco", 1), ("Mine_scaled_1200_1200_1200.sco", 2), ("house.sco", 3), ("start.sco", 4), ("lamp.sco", 5), ("arm.sco", 6)];
        for (f, id) in objs {
            doc.tiles.get_mut(&k).unwrap().tile.objects.push(MapObject { file: f.into(), id, pos: [150.0 + id as f64, 150.0, 0.0], var_parent: (id == 6).then_some(5), ..Default::default() });
        }
        doc.global.entry_points.push(omsi_map::EntryPoint { object_id: 4, ..Default::default() });
        let mix = vec!["mine.sco".to_string()];
        let c = org + DVec2::new(153.0, 150.0);
        let ids = |doc: &Document| doc.tiles[&k].tile.objects.iter().map(|o| o.id).collect::<Vec<_>>();
        hist.begin("palette");
        let opts = Options { erase: EraseScope::Palette, falloff: 0.0, ..Default::default() };
        assert_eq!(clear(&mut doc, &mut hist, &mut a, c, 20.0, &mix, &opts, 1.0, &mut Rng::new(1)), 2);
        hist.commit();
        assert_eq!(ids(&doc), vec![3, 4, 5, 6]);
        // everything but the start point and the lamp an arm hangs on
        hist.begin("all");
        let opts = Options { erase: EraseScope::Everything, ..opts };
        assert_eq!(clear(&mut doc, &mut hist, &mut a, c, 20.0, &mix, &opts, 1.0, &mut Rng::new(1)), 2);
        hist.commit();
        assert_eq!(ids(&doc), vec![4, 5]);
        hist.undo(&mut doc);
        hist.undo(&mut doc);
        assert_eq!(ids(&doc).len(), 6);
        // (a slow eraser takes some each tick, not all)
        let slow = Options { erase: EraseScope::Everything, falloff: 0.0, ..Default::default() };
        hist.begin("slow");
        let n = clear(&mut doc, &mut hist, &mut a, c, 20.0, &mix, &slow, 0.0, &mut Rng::new(1));
        hist.commit();
        assert_eq!(n, 0);
    }

    #[test]
    fn an_outline_is_filled_spaced_and_cleared() {
        let mut doc = flat_map(2);
        let mut hist = History::default();
        let mut a = assets();
        let mix = vec!["Sceneryobjects\\Trees\\a.sco".to_string()];
        let poly = vec![DVec2::new(250.0, 100.0), DVec2::new(350.0, 100.0), DVec2::new(350.0, 200.0), DVec2::new(250.0, 200.0)];
        let old = vec![DVec2::new(300.0, 150.0)];
        let pts = fill_spots(&poly, &old, 8.0, &mut Rng::new(3));
        // (random sequential packing fills some 0.55..0.75 of 1 / spacing²)
        assert!((80..=130).contains(&pts.len()), "{}", pts.len());
        let all: Vec<DVec2> = pts.iter().chain(&old).copied().collect();
        for (i, p) in all.iter().enumerate() {
            assert!(crate::osm_green::inside(&poly, *p) || i == all.len() - 1);
            for q in &all[i + 1..] {
                assert!((*p - *q).length() >= 8.0 - 1e-9);
            }
        }
        hist.begin("sow");
        let n = sow_n(&mut doc, &mut hist, &mut a, &mix, &hard(), DVec2::new(300.0, 150.0), 40.0, 1, 200, &mut Rng::new(5)).len();
        sow_n(&mut doc, &mut hist, &mut a, &mix, &hard(), DVec2::new(500.0, 150.0), 20.0, 1, 50, &mut Rng::new(5));
        let gone = clear_inside(&mut doc, &mut hist, &mut a, &poly, &mix, EraseScope::Plants);
        hist.commit();
        assert!(gone > 0 && gone <= n);
        assert!(plants_round(&doc, &mut a, &poly, 0.0, &mix).iter().all(|p| !crate::osm_green::inside(&poly, *p)));
        assert!(!plants_near(&doc, &mut a, DVec2::new(500.0, 150.0), 25.0, &mix).is_empty());
    }
}
