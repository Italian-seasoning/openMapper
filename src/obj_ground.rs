//! Objects turned into ground (the Terrain tool's "Objects to ground"): a hill, an
//! embankment or a custom shape modelled as an object becomes the tile's own ground. Its
//! top (the faces that look up) is laid out on a fine grid; the terrain samples under it take
//! its height and those round it ease back to the ground as it was over a blend width; the
//! ground under it is painted with a ground layer, its edge feathered. The editor's side
//! (picking the objects, one undo step, removing them) is in `editor/terrain_tools.rs`.

use glam::{DVec2, DVec3};

use crate::doc::{mask_size, tile_of, tile_origin, tile_size, Document};
use crate::history::History;

/// How objects are turned into ground.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// The ground takes the shape of the objects' top.
    pub shape: bool,
    /// Added to the top's height (m): a little below zero keeps a kept object's own surface
    /// showing over the ground.
    pub offset: f32,
    /// How far round the objects the ground eases back to its own height (m).
    pub blend: f32,
    /// The ground under them is painted with `layer`.
    pub paint: bool,
    /// The ground layer (index into the map's ground textures; 0 the base ground).
    pub layer: usize,
    /// How far out the paint fades round their edge (m; 0 a hard edge).
    pub paint_edge: f32,
    /// The objects are removed once the ground has their shape.
    pub remove: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { shape: true, offset: 0.0, blend: 8.0, paint: true, layer: 1, paint_edge: 2.0, remove: true }
    }
}

/// A smooth step from 0 to 1.
pub fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The objects' top laid out on a grid (world x, y): the height of the highest upward face
/// over each cell, and for every cell the nearest cell the top covers, so the distance to the
/// top's edge and the height there are known everywhere round it.
pub struct Footprint {
    /// The grid's south-west corner (world) and its cells' size (m).
    org: DVec2,
    step: f64,
    w: usize,
    h: usize,
    /// The top's height over each cell (NaN: the top does not cover it).
    z: Vec<f32>,
    /// The nearest covered cell of each cell (-1: none).
    seed: Vec<i32>,
}

impl Footprint {
    /// The top of these faces (world triangles), the grid reaching `pad` metres round them.
    /// None when there are none, or they are too large to lay out.
    pub fn build(tris: &[(DVec3, DVec3, DVec3)], pad: f64) -> Option<Footprint> {
        let (mut lo, mut hi) = (DVec2::splat(f64::MAX), DVec2::splat(f64::MIN));
        for (a, b, c) in tris {
            for p in [a, b, c] {
                lo = lo.min(p.truncate());
                hi = hi.max(p.truncate());
            }
        }
        if !lo.x.is_finite() || hi.x < lo.x {
            return None;
        }
        lo -= DVec2::splat(pad);
        hi += DVec2::splat(pad);
        let span = (hi - lo).max_element();
        // (half a metre, coarser for a large object: no more than about 1500 cells across)
        let step = (span / 1500.0).max(0.5);
        let (w, h) = (((hi.x - lo.x) / step).ceil() as usize + 1, ((hi.y - lo.y) / step).ceil() as usize + 1);
        if w * h > 4_000_000 {
            return None;
        }
        let mut z = vec![f32::NAN; w * h];
        for &(a, b, c) in tris {
            let tlo = a.truncate().min(b.truncate()).min(c.truncate());
            let thi = a.truncate().max(b.truncate()).max(c.truncate());
            let (i0, j0) = (((tlo.x - lo.x) / step).floor().max(0.0) as usize, ((tlo.y - lo.y) / step).floor().max(0.0) as usize);
            let (i1, j1) = ((((thi.x - lo.x) / step).ceil() as usize).min(w - 1), (((thi.y - lo.y) / step).ceil() as usize).min(h - 1));
            for j in j0..=j1 {
                for i in i0..=i1 {
                    let p = lo + DVec2::new((i as f64 + 0.5) * step, (j as f64 + 0.5) * step);
                    let Some(fz) = crate::ed_surface::face_z(a, b, c, p) else { continue };
                    let cell = &mut z[j * w + i];
                    // (the highest face: a hill's top, not a face under it)
                    if cell.is_nan() || fz as f32 > *cell {
                        *cell = fz as f32;
                    }
                }
            }
        }
        let mut fp = Footprint { org: lo, step, w, h, z, seed: Vec::new() };
        fp.spread();
        Some(fp)
    }

    /// The nearest covered cell of every cell, by two sweeps over the grid each taking a
    /// neighbour's nearest when it is nearer (close to the true distance, and quick).
    fn spread(&mut self) {
        let (w, h) = (self.w, self.h);
        self.seed = (0..w * h).map(|i| if self.z[i].is_nan() { -1 } else { i as i32 }).collect();
        let d2 = |seed: i32, i: usize| -> i64 {
            if seed < 0 {
                return i64::MAX;
            }
            let (sx, sy) = (seed as i64 % w as i64, seed as i64 / w as i64);
            let (x, y) = (i as i64 % w as i64, i as i64 / w as i64);
            (sx - x) * (sx - x) + (sy - y) * (sy - y)
        };
        let pass = |seed: &mut Vec<i32>, order: &mut dyn Iterator<Item = usize>, ahead: &[(i64, i64)]| {
            for i in order {
                let (x, y) = ((i % w) as i64, (i / w) as i64);
                for (dx, dy) in ahead {
                    let (nx, ny) = (x + dx, y + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let s = seed[ny as usize * w + nx as usize];
                    if d2(s, i) < d2(seed[i], i) {
                        seed[i] = s;
                    }
                }
            }
        };
        let mut seed = std::mem::take(&mut self.seed);
        pass(&mut seed, &mut (0..w * h), &[(-1, 0), (0, -1), (-1, -1), (1, -1)]);
        pass(&mut seed, &mut (0..w * h).rev(), &[(1, 0), (0, 1), (1, 1), (-1, 1)]);
        self.seed = seed;
    }

    /// How many cells the top covers.
    pub fn covered(&self) -> usize {
        self.z.iter().filter(|z| !z.is_nan()).count()
    }

    /// The grid's extent (world).
    pub fn bounds(&self) -> (DVec2, DVec2) {
        (self.org, self.org + DVec2::new(self.w as f64, self.h as f64) * self.step)
    }

    /// At `p`: how far it is from the top (0 under it) and the top's height there (or at the
    /// nearest place it covers). None outside the grid, or when nothing is covered.
    pub fn at(&self, p: DVec2) -> Option<(f64, f64)> {
        let q = (p - self.org) / self.step;
        if q.x < 0.0 || q.y < 0.0 {
            return None;
        }
        let (i, j) = (q.x as usize, q.y as usize);
        if i >= self.w || j >= self.h {
            return None;
        }
        let k = j * self.w + i;
        if !self.z[k].is_nan() {
            return Some((0.0, self.z[k] as f64));
        }
        let s = self.seed[k];
        if s < 0 {
            return None;
        }
        let s = s as usize;
        let c = self.org + DVec2::new((s % self.w) as f64 + 0.5, (s / self.w) as f64 + 0.5) * self.step;
        // (measured to the covered cell's near side, not its middle)
        Some((((p - c).length() - self.step * 0.5).max(1e-3), self.z[s] as f64))
    }
}

/// `layer` painted where `cover` (0 to 1 at a world point) says, between `lo` and `hi`: kept
/// where it was painted more, and the layers drawn over it giving way as under the Paint
/// brush (the base ground, layer 0, is painted by taking the others away). Touches the tiles
/// in the open history step. How many texels it painted.
pub fn paint(doc: &mut Document, hist: &mut History, layer: usize, lo: DVec2, hi: DVec2, cover: impl Fn(DVec2) -> f64) -> usize {
    let layers = doc.global.ground_textures.len();
    if layer >= layers || layers == 0 {
        return 0;
    }
    doc.sync_mask_slots();
    let sizes: Vec<usize> = doc.global.ground_textures.iter().map(mask_size).collect();
    let ts = tile_size();
    let (t0, t1) = (tile_of(lo), tile_of(hi));
    let mut painted = 0;
    for ty in t0.1..=t1.1 {
        for tx in t0.0..=t1.0 {
            let key = (tx, ty);
            if !doc.tiles.contains_key(&key) {
                continue;
            }
            hist.touch_tile(doc, key);
            let org = tile_origin(key);
            let t = doc.tiles.get_mut(&key).unwrap();
            let mut changed = false;
            for li in layer.max(1)..layers {
                let up = li == layer;
                if !up && t.masks[li].is_none() {
                    continue;
                }
                let n = sizes[li];
                let texel = ts / n as f64;
                let x0 = ((lo.x - org.x) / texel).floor().max(0.0) as usize;
                let x1 = (((hi.x - org.x) / texel).ceil().max(0.0) as usize).min(n);
                let y0 = ((lo.y - org.y) / texel).floor().max(0.0) as usize;
                let y1 = (((hi.y - org.y) / texel).ceil().max(0.0) as usize).min(n);
                if x1 <= x0 || y1 <= y0 {
                    continue;
                }
                let mask = t.masks[li].get_or_insert_with(|| vec![0u8; n * n]);
                if mask.len() != n * n {
                    *mask = vec![0u8; n * n];
                }
                for yi in y0..y1 {
                    for xi in x0..x1 {
                        let p = org + DVec2::new((xi as f64 + 0.5) * texel, (yi as f64 + 0.5) * texel);
                        let k = cover(p).clamp(0.0, 1.0);
                        if k <= 0.0 {
                            continue;
                        }
                        // (row 0 is the north edge)
                        let a = &mut mask[(n - 1 - yi) * n + xi];
                        let v = *a as f64;
                        let nv = (if up { v.max(255.0 * k) } else { v * (1.0 - k) }).round().clamp(0.0, 255.0) as u8;
                        if nv != *a {
                            *a = nv;
                            changed = true;
                            if up || layer == 0 {
                                painted += 1;
                            }
                        }
                    }
                }
            }
            if changed {
                t.touch_masks();
            }
        }
    }
    painted
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square 20 m across at (100..120, 100..120), its top sloping from 5 m in the west to 7 m
    /// in the east (two triangles, upward).
    fn square() -> Vec<(DVec3, DVec3, DVec3)> {
        let (a, b, c, d) = (DVec3::new(100.0, 100.0, 5.0), DVec3::new(120.0, 100.0, 7.0), DVec3::new(120.0, 120.0, 7.0), DVec3::new(100.0, 120.0, 5.0));
        vec![(a, b, c), (a, c, d)]
    }

    #[test]
    fn the_top_is_found_under_the_object_and_measured_round_it() {
        let fp = Footprint::build(&square(), 10.0).unwrap();
        let (d, z) = fp.at(DVec2::new(110.0, 110.0)).unwrap();
        assert_eq!(d, 0.0);
        assert!((z - 6.0).abs() < 0.1, "{z}");
        // 4 m east of its east edge: that far out, at the edge's height
        let (d, z) = fp.at(DVec2::new(124.0, 110.0)).unwrap();
        assert!((d - 4.0).abs() < 0.6, "{d}");
        assert!((z - 7.0).abs() < 0.1, "{z}");
        // a corner's distance runs to the corner
        let (d, _) = fp.at(DVec2::new(123.0, 124.0)).unwrap();
        assert!((d - 5.0).abs() < 0.7, "{d}");
        // beyond the grid, nothing
        assert!(fp.at(DVec2::new(200.0, 110.0)).is_none());
    }

    #[test]
    fn the_highest_face_is_the_top() {
        let mut tris = square();
        // a floor under it, at 1 m
        for (a, b, c) in square() {
            tris.push((DVec3::new(a.x, a.y, 1.0), DVec3::new(b.x, b.y, 1.0), DVec3::new(c.x, c.y, 1.0)));
        }
        let fp = Footprint::build(&tris, 2.0).unwrap();
        assert!(fp.at(DVec2::new(101.0, 110.0)).unwrap().1 > 4.9);
    }
}
