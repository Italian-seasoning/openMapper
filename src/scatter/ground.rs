//! Where the scatter brush may put an item: not on a road, in water or on another object,
//! only on the ground textures chosen, no steeper and no higher or lower than the limits.
//! The roads are read once a tile for a whole stroke (a city's tiles hold hundreds), into
//! cells, so each of the many tries of a stroke looks at a few points only.

use std::collections::{HashMap, HashSet};

use glam::DVec2;

use super::Options;
use crate::assets::Assets;
use crate::doc::{tile_of, tile_origin, tile_size, Document, TileKey};

/// The road cells' edge (m).
const CELL: f64 = 20.0;

/// A road's half width when its type is not known yet (m).
const HALF_UNKNOWN: f64 = 4.0;

/// An object's ground plan, as obstacles are tested against it.
struct Footprint {
    pos: DVec2,
    right: DVec2,
    fwd: DVec2,
    lo: DVec2,
    hi: DVec2,
}

impl Footprint {
    fn holds(&self, p: DVec2, gap: f64) -> bool {
        let d = p - self.pos;
        let (x, y) = (d.dot(self.right), d.dot(self.fwd));
        x >= self.lo.x - gap && x <= self.hi.x + gap && y >= self.lo.y - gap && y <= self.hi.y + gap
    }
}

/// What a stroke knows of the ground round it.
#[derive(Default)]
pub struct Ground {
    /// Roads' half widths by type (lowercased file).
    half: HashMap<String, f64>,
    /// Points along the roads every 2 m with their half width, by cell.
    roads: HashMap<(i64, i64), Vec<(DVec2, f64)>>,
    road_tiles: HashSet<TileKey>,
    widest: f64,
    obstacles: Vec<Footprint>,
    /// The ground textures it may stand on (layer numbers; None: any).
    layers: Option<Vec<usize>>,
}

impl Ground {
    /// For a stroke: a road's half width is `half`'s for its type, else its model's (when it
    /// is read), else 4 m.
    pub fn new(half: HashMap<String, f64>) -> Ground {
        Ground { half, ..Default::default() }
    }

    /// Read what a circle needs: the roads of the tiles round it (once a stroke), the objects
    /// in it that are not of the palette, the ground textures chosen.
    pub fn prepare(&mut self, doc: &Document, mut assets: Option<&mut Assets>, opts: &Options, mix: &[String], c: DVec2, r: f64) {
        if opts.avoid_roads {
            // (a road starts on one tile and may run on into the next)
            let ts = tile_size();
            let (a, b) = (tile_of(c - DVec2::splat(r + ts)), tile_of(c + DVec2::splat(r + ts)));
            for x in a.0..=b.0 {
                for y in a.1..=b.1 {
                    if self.road_tiles.insert((x, y)) {
                        self.read_roads(doc, assets.as_deref_mut(), (x, y));
                    }
                }
            }
        }
        self.obstacles.clear();
        if opts.avoid_objects {
            let reach = r + opts.object_gap + 30.0;
            for k in crate::plants::tiles_near(doc, c, reach) {
                let org = tile_origin(k);
                for o in &doc.tiles[&k].tile.objects {
                    let pos = org + DVec2::new(o.pos[0], o.pos[1]);
                    if (pos - c).length() > reach || super::in_mix(&o.file, mix) {
                        continue;
                    }
                    let h = o.rot[0];
                    let (right, fwd) = (crate::roads::right(h), crate::roads::dir(h));
                    // (a model not read yet counts as a post a metre round)
                    let (lo, hi) = match assets.as_deref_mut().and_then(|a| a.object(&o.file)) {
                        Some(m) => (DVec2::new(m.lo.x as f64, m.lo.y as f64), DVec2::new(m.hi.x as f64, m.hi.y as f64)),
                        None => (DVec2::splat(-0.5), DVec2::splat(0.5)),
                    };
                    self.obstacles.push(Footprint { pos, right, fwd, lo, hi });
                }
            }
        }
        self.layers = chosen_layers(doc, opts);
    }

    /// Read every tile's roads (for a whole outline or line).
    pub fn prepare_all(&mut self, doc: &Document, assets: Option<&mut Assets>, opts: &Options, mix: &[String], pts: &[DVec2]) {
        if pts.is_empty() {
            return;
        }
        let (lo, hi) = pts.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        self.prepare(doc, assets, opts, mix, (lo + hi) * 0.5, (hi - lo).length() * 0.5 + opts.line_offset + opts.line_jitter);
    }

    fn read_roads(&mut self, doc: &Document, mut assets: Option<&mut Assets>, k: TileKey) {
        let Some(t) = doc.tiles.get(&k) else { return };
        for sp in t.tile.splines.iter().filter(|s| !s.deleted) {
            // (the editor's own record of the type, else its model's, else a guess)
            let half = self.half.get(&sp.file.to_lowercase()).copied().or_else(|| assets.as_deref_mut().and_then(|a| a.spline(&sp.file)).map(|m| m.half_width as f64).filter(|h| *h > 0.0)).unwrap_or(HALF_UNKNOWN);
            self.widest = self.widest.max(half);
            let curve = omsi_geometry::SplineCurve::from_map(sp, tile_origin(k));
            let n = (sp.length / 2.0).ceil().max(1.0) as usize;
            for i in 0..=n {
                let q = curve.point_at(sp.length * i as f64 / n as f64).truncate();
                self.roads.entry(cell(q)).or_default().push((q, half));
            }
        }
    }

    /// Is `p` on a road or within `gap` of one.
    pub fn on_road(&self, p: DVec2, gap: f64) -> bool {
        let (cx, cy) = cell(p);
        let n = ((self.widest + gap + 1.0) / CELL).ceil() as i64;
        (cx - n..=cx + n).any(|x| (cy - n..=cy + n).any(|y| self.roads.get(&(x, y)).map(|v| v.iter().any(|(q, h)| (*q - p).length() < h + gap)).unwrap_or(false)))
    }

    /// May an item stand at `p` (the tile is there: `doc.tiles` holds it).
    pub fn allows(&self, doc: &Document, opts: &Options, p: DVec2) -> bool {
        if opts.avoid_roads && self.on_road(p, opts.road_gap) {
            return false;
        }
        if opts.avoid_objects && self.obstacles.iter().any(|o| o.holds(p, opts.object_gap)) {
            return false;
        }
        if opts.avoid_water && in_water(doc, p) {
            return false;
        }
        if opts.height_limit {
            let z = doc.ground(p);
            if z < opts.height_lo.min(opts.height_hi) || z > opts.height_hi.max(opts.height_lo) {
                return false;
            }
        }
        if opts.max_slope < 89.9 && slope_deg(doc, p) > opts.max_slope {
            return false;
        }
        self.layers.as_ref().is_none_or(|layers| layers.contains(&ground_layer(doc, p)))
    }
}

fn cell(p: DVec2) -> (i64, i64) {
    ((p.x / CELL).floor() as i64, (p.y / CELL).floor() as i64)
}

/// The layers of the textures chosen that this map has (None: any ground, also when the map
/// has none of them: a preset made on another map does not stop the brush).
pub fn chosen_layers(doc: &Document, opts: &Options) -> Option<Vec<usize>> {
    if opts.grounds.is_empty() {
        return None;
    }
    let layers: Vec<usize> = doc.global.ground_textures.iter().enumerate().filter(|(_, g)| opts.grounds.iter().any(|n| n.eq_ignore_ascii_case(&g.texture))).map(|(i, _)| i).collect();
    (!layers.is_empty()).then_some(layers)
}

/// Is `p` under a tile's water.
pub fn in_water(doc: &Document, p: DVec2) -> bool {
    let k = tile_of(p);
    let Some(w) = doc.tiles.get(&k).and_then(|t| t.water) else { return false };
    let org = tile_origin(k);
    crate::plan::geom::water_level(w, tile_size(), p.x - org.x, p.y - org.y) > doc.ground(p) + 0.05
}

/// How steep the ground is at `p` (degrees), over a metre either way.
pub fn slope_deg(doc: &Document, p: DVec2) -> f64 {
    let h = |d: DVec2| doc.ground(p + d);
    let gx = (h(DVec2::X) - h(-DVec2::X)) * 0.5;
    let gy = (h(DVec2::Y) - h(-DVec2::Y)) * 0.5;
    (gx * gx + gy * gy).sqrt().atan().to_degrees()
}

/// The ground texture that shows at `p`: the topmost layer painted more than half there
/// (0, the base ground, where none is).
pub fn ground_layer(doc: &Document, p: DVec2) -> usize {
    let k = tile_of(p);
    let Some(t) = doc.tiles.get(&k) else { return 0 };
    let org = tile_origin(k);
    let ts = tile_size();
    for (li, g) in doc.global.ground_textures.iter().enumerate().skip(1).rev() {
        let Some(Some(mask)) = t.masks.get(li) else { continue };
        let size = crate::doc::mask_size(g);
        if mask.len() != size * size {
            continue;
        }
        let texel = ts / size as f64;
        let xi = (((p.x - org.x) / texel).floor() as i64).clamp(0, size as i64 - 1) as usize;
        let yi = (((p.y - org.y) / texel).floor() as i64).clamp(0, size as i64 - 1) as usize;
        // (row 0 is the north edge)
        if mask[(size - 1 - yi) * size + xi] > 127 {
            return li;
        }
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::tests::flat_map;
    use omsi_map::MapSpline;

    fn assets() -> Assets {
        Assets::new(std::env::temp_dir().join("openmapper-no-omsi"), std::env::temp_dir().join("openmapper-no-content"))
    }

    #[test]
    fn roads_water_slopes_heights_and_textures_keep_items_off() {
        let mut doc = flat_map(2);
        let mut a = assets();
        // a road along y = 150 on the first tile, 100 m long
        let org = tile_origin((0, 0));
        let road = MapSpline { file: "Splines\\road.sli".into(), id: 900, pos: [100.0 - org.x, 150.0 - org.y, 0.0], heading: 90.0, length: 100.0, ..Default::default() };
        doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.push(road);
        let mut half = HashMap::new();
        half.insert("splines\\road.sli".to_string(), 3.0);
        let mut g = Ground::new(half);
        let opts = Options::default();
        g.prepare(&doc, Some(&mut a), &opts, &[], DVec2::new(150.0, 150.0), 30.0);
        assert!(!g.allows(&doc, &opts, DVec2::new(150.0, 152.0)));
        assert!(!g.allows(&doc, &opts, DVec2::new(150.0, 153.8)), "within the gap");
        assert!(g.allows(&doc, &opts, DVec2::new(150.0, 160.0)));
        assert!(g.allows(&doc, &Options { avoid_roads: false, ..opts.clone() }, DVec2::new(150.0, 150.0)));
        // heights
        let z = doc.ground(DVec2::new(150.0, 180.0));
        let high = Options { height_limit: true, height_lo: z + 5.0, height_hi: z + 50.0, ..opts.clone() };
        assert!(!g.allows(&doc, &high, DVec2::new(150.0, 180.0)));
        assert_eq!(slope_deg(&doc, DVec2::new(150.0, 180.0)), 0.0);
        // water over the second tile
        let k = tile_of(DVec2::new(450.0, 150.0));
        doc.tiles.get_mut(&k).unwrap().water = Some([z as f32 + 2.0; 4]);
        assert!(in_water(&doc, DVec2::new(450.0, 150.0)));
        assert!(!g.allows(&doc, &opts, DVec2::new(450.0, 150.0)));
        assert!(g.allows(&doc, &Options { avoid_water: false, ..opts.clone() }, DVec2::new(450.0, 150.0)));
    }

    #[test]
    fn the_texture_on_top_is_the_one_that_counts() {
        let mut doc = flat_map(1);
        doc.global.ground_textures = vec![Default::default(), omsi_map::global::GroundTex { texture: "grass.dds".into(), params: [4.0, 1.0, 1.0], ..Default::default() }];
        doc.sync_mask_slots();
        let k = *doc.tiles.keys().next().unwrap();
        let org = tile_origin(k);
        let size = crate::doc::mask_size(&doc.global.ground_textures[1]);
        // the west half painted with grass
        let mut mask = vec![0u8; size * size];
        for row in 0..size {
            for x in 0..size / 2 {
                mask[row * size + x] = 255;
            }
        }
        doc.tiles.get_mut(&k).unwrap().masks[1] = Some(mask);
        let west = org + DVec2::new(30.0, 150.0);
        let east = org + DVec2::new(250.0, 150.0);
        assert_eq!(ground_layer(&doc, west), 1);
        assert_eq!(ground_layer(&doc, east), 0);
        let mut a = assets();
        let opts = Options { grounds: vec!["Grass.dds".into()], avoid_roads: false, ..Default::default() };
        let mut g = Ground::default();
        g.prepare(&doc, Some(&mut a), &opts, &[], west, 10.0);
        assert!(g.allows(&doc, &opts, west));
        assert!(!g.allows(&doc, &opts, east));
        // (a texture this map lacks does not stop the brush)
        let other = Options { grounds: vec!["sand.dds".into()], ..opts };
        assert!(chosen_layers(&doc, &other).is_none());
    }

    #[test]
    fn objects_keep_items_off_their_ground_plan() {
        let mut doc = flat_map(1);
        let mut a = assets();
        let k = *doc.tiles.keys().next().unwrap();
        let org = tile_origin(k);
        doc.tiles.get_mut(&k).unwrap().tile.objects.push(omsi_map::MapObject { file: "Sceneryobjects\\house.sco".into(), id: 77, pos: [150.0, 150.0, 0.0], ..Default::default() });
        let opts = Options { avoid_objects: true, object_gap: 2.0, avoid_roads: false, ..Default::default() };
        let mut g = Ground::default();
        let c = org + DVec2::new(150.0, 150.0);
        g.prepare(&doc, Some(&mut a), &opts, &[], c, 20.0);
        // (its model is not read: a post half a metre round, and the gap)
        assert!(!g.allows(&doc, &opts, c + DVec2::new(2.0, 0.0)));
        assert!(g.allows(&doc, &opts, c + DVec2::new(3.0, 0.0)));
        // the palette's own are no obstacles
        g.prepare(&doc, Some(&mut a), &opts, &["sceneryobjects\\HOUSE.sco".into()], c, 20.0);
        assert!(g.allows(&doc, &opts, c + DVec2::new(1.0, 0.0)));
    }
}
