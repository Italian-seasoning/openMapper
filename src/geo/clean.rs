//! Cleaning loaded terrain heights: the single pixels the elevation data gets wrong (a
//! building, a bridge or a hole the radar saw, tens of metres off the ground round it) taken
//! out, and the water of OpenStreetMap's lakes and rivers laid flat at the height of its
//! banks (the radar sees no level surface on water).

use std::collections::BTreeSet;

use glam::DVec2;

use crate::doc::{tile_origin, tile_size, Document, TileKey};
use crate::osm_green::inside;

/// A pixel this far off the median of the ones round it (m), more than twice as far as
/// they lie apart, is a spike.
const SPIKE: f32 = 4.0;

/// Single-pixel spikes and pits taken out of a grid of heights (`w` × `h`, row by row): a
/// pixel standing far off the median of its eight neighbours, while they lie close
/// together, takes their median. A cliff's pixels have neighbours far apart and stay. How
/// many were taken out.
pub fn despike(hs: &mut [f32], w: usize, h: usize) -> usize {
    if w < 3 || h < 3 || hs.len() < w * h {
        return 0;
    }
    let src = hs.to_vec();
    let mut n = 0;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let mut nb = [0.0f32; 8];
            let mut i = 0;
            for dy in 0..3 {
                for dx in 0..3 {
                    if (dx, dy) != (1, 1) {
                        nb[i] = src[(y + dy - 1) * w + x + dx - 1];
                        i += 1;
                    }
                }
            }
            nb.sort_by(|a, b| a.total_cmp(b));
            let median = (nb[3] + nb[4]) * 0.5;
            // (the spread without the highest and the lowest: one more odd pixel beside does
            // not hide this one)
            let spread = nb[6] - nb[1];
            if (src[y * w + x] - median).abs() > SPIKE + 2.0 * spread {
                hs[y * w + x] = median;
                n += 1;
            }
        }
    }
    n
}

/// The ground under water areas laid flat at their banks' height, on the tiles in `keys`
/// (inside a step the caller has open, the tiles already touched). The banks' height is
/// the lower quarter of the ground along the area's edge: the water's edge, not the top of a
/// slope beside it. How many areas were laid flat.
pub fn flatten_water(doc: &mut Document, keys: &BTreeSet<TileKey>, areas: &[Vec<DVec2>], islands: &[Vec<DVec2>]) -> usize {
    let mut n = 0;
    for area in areas.iter().filter(|a| a.len() >= 4) {
        let mut banks = Vec::new();
        for w in area.windows(2) {
            let steps = ((w[1] - w[0]).length() / 5.0).ceil().max(1.0) as usize;
            for i in 0..steps {
                if let Some(h) = doc.height_at(w[0] + (w[1] - w[0]) * (i as f64 / steps as f64)) {
                    banks.push(h);
                }
            }
        }
        if banks.is_empty() {
            continue;
        }
        banks.sort_by(|a, b| a.total_cmp(b));
        let level = banks[banks.len() / 4];
        let (lo, hi) = area.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
        let mut any = false;
        for k in keys {
            let org = tile_origin(*k);
            if org.x > hi.x || org.y > hi.y || org.x + tile_size() < lo.x || org.y + tile_size() < lo.y {
                continue;
            }
            let Some(t) = doc.tiles.get_mut(k) else { continue };
            let s = t.terrain.samples();
            let cell = tile_size() / (s - 1).max(1) as f64;
            let mut changed = false;
            for j in 0..s {
                for i in 0..s {
                    let p = org + DVec2::new(i as f64, j as f64) * cell;
                    if p.x < lo.x || p.y < lo.y || p.x > hi.x || p.y > hi.y || !inside(area, p) || islands.iter().any(|isl| inside(isl, p)) {
                        continue;
                    }
                    t.terrain.heights[j * s + i] = level;
                    changed = true;
                }
            }
            if changed {
                t.touch_terrain();
                any = true;
            }
        }
        n += any as usize;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spike_and_a_pit_go_but_a_cliff_stays() {
        let (w, h) = (8, 6);
        // a gentle slope, a cliff 30 m high from x = 5 on
        let mut hs: Vec<f32> = (0..w * h).map(|i| (i % w) as f32 * 0.5 + if i % w >= 5 { 30.0 } else { 0.0 }).collect();
        let was = hs.clone();
        hs[2 * w + 2] += 40.0;
        hs[3 * w + 3] -= 25.0;
        assert_eq!(despike(&mut hs, w, h), 2);
        assert!((hs[2 * w + 2] - was[2 * w + 2]).abs() < 0.6, "{}", hs[2 * w + 2]);
        assert!((hs[3 * w + 3] - was[3 * w + 3]).abs() < 0.6, "{}", hs[3 * w + 3]);
        // the cliff's edge is no spike
        let mut cliff = was.clone();
        assert_eq!(despike(&mut cliff, w, h), 0);
        assert_eq!(cliff, was);
    }

    #[test]
    fn a_lake_is_laid_flat_at_its_banks() {
        let _grid = crate::doc::one_map();
        let mut doc = crate::selection::tests::flat_map(2);
        // ground rising to the east; the radar's water surface bumpy
        for t in doc.tiles.values_mut() {
            let s = t.terrain.samples();
            for j in 0..s {
                for i in 0..s {
                    t.terrain.heights[j * s + i] = 10.0 + i as f32 * 0.01 + ((i * 7 + j * 3) % 5) as f32 * 0.3;
                }
            }
        }
        let lake = vec![DVec2::new(100.0, 100.0), DVec2::new(200.0, 100.0), DVec2::new(200.0, 200.0), DVec2::new(100.0, 200.0), DVec2::new(100.0, 100.0)];
        let island = vec![DVec2::new(140.0, 140.0), DVec2::new(160.0, 140.0), DVec2::new(160.0, 160.0), DVec2::new(140.0, 160.0), DVec2::new(140.0, 140.0)];
        let outside = doc.tiles[&(0, 0)].height_at(50.0, 50.0);
        let on_island = doc.tiles[&(0, 0)].height_at(150.0, 150.0);
        let keys: BTreeSet<TileKey> = doc.tiles.keys().copied().collect();
        assert_eq!(flatten_water(&mut doc, &keys, &[lake], &[island]), 1);
        let t = &doc.tiles[&(0, 0)];
        let (a, b) = (t.height_at(120.0, 120.0), t.height_at(185.0, 175.0));
        assert!((a - b).abs() < 1e-4, "flat: {a} {b}");
        assert!((10.0..11.5).contains(&a), "at the banks: {a}");
        assert_eq!(t.height_at(50.0, 50.0), outside);
        assert_eq!(t.height_at(150.0, 150.0), on_island);
    }
}
