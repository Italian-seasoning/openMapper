//! The fine surface made the map's terrain: each terrain sample the mean of the ground cells
//! round it, the holes under buildings filled from their edges, written in place of the
//! ground or blended into it towards the edges of what was measured, in one undo step.

use glam::DVec2;
use omsi_map::TERRAIN_SAMPLES;

use super::Surface;
use crate::doc::{tile_origin, tile_size, Document, TileKey};
use crate::history::History;
use crate::i18n::tr;

/// How the heights go onto the ground.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lay {
    /// Blended into the ground over `blend` metres at the edges (else in its place).
    pub blend: bool,
    pub blend_width: f64,
    /// Added to every height (m).
    pub offset: f32,
}

impl Default for Lay {
    fn default() -> Self {
        Lay { blend: false, blend_width: 20.0, offset: 0.0 }
    }
}

/// The surface brought down to the terrain's samples: a grid at the samples' spacing over
/// the world, with what each sample gets and how much of it (0 keeps the ground as it is).
pub struct Coarse {
    pub origin: DVec2,
    pub step: f64,
    pub w: usize,
    pub h: usize,
    pub height: Vec<f32>,
    pub weight: Vec<f32>,
}

impl Coarse {
    fn at(&self, p: DVec2) -> Option<usize> {
        let q = ((p - self.origin) / self.step).round();
        (q.x >= 0.0 && q.y >= 0.0 && (q.x as usize) < self.w && (q.y as usize) < self.h).then(|| q.y as usize * self.w + q.x as usize)
    }
}

/// A min (`max` false) or max filter of a square `r` cells round, NaN left out.
fn square_filter(v: &[f32], w: usize, h: usize, r: usize, max: bool) -> Vec<f32> {
    let pick = |a: f32, b: f32| if !a.is_finite() { b } else if !b.is_finite() { a } else if max { a.max(b) } else { a.min(b) };
    let mut rows = vec![f32::NAN; w * h];
    for j in 0..h {
        for i in 0..w {
            let mut m = f32::NAN;
            for ii in i.saturating_sub(r)..=(i + r).min(w - 1) {
                m = pick(m, v[j * w + ii]);
            }
            rows[j * w + i] = m;
        }
    }
    let mut out = vec![f32::NAN; w * h];
    for j in 0..h {
        for i in 0..w {
            let mut m = f32::NAN;
            for jj in j.saturating_sub(r)..=(j + r).min(h - 1) {
                m = pick(m, rows[jj * w + i]);
            }
            // (a cell with no ground of its own stays without)
            out[j * w + i] = if v[j * w + i].is_finite() { m } else { f32::NAN };
        }
    }
    out
}

/// The ground the terrain is made from: for a cloud without classes, the lowest points
/// opened (cars, bushes and walls narrower than about 6 m taken off).
fn terrain_ground(s: &Surface) -> std::borrow::Cow<'_, [f32]> {
    if s.classified {
        return std::borrow::Cow::Borrowed(&s.ground);
    }
    let r = (3.0 / s.cell).ceil() as usize;
    let low = square_filter(&s.ground, s.w, s.h, r, false);
    std::borrow::Cow::Owned(square_filter(&low, s.w, s.h, r, true))
}

/// Holes inside what was measured filled from their edges, each cell the mean of its filled
/// neighbours, ring by ring.
fn fill(v: &mut [f32], inside: &[bool], w: usize, h: usize) {
    loop {
        let mut fresh = Vec::new();
        for j in 0..h {
            for i in 0..w {
                let k = j * w + i;
                if v[k].is_finite() || !inside[k] {
                    continue;
                }
                let (mut s, mut n) = (0.0, 0.0);
                for jj in j.saturating_sub(1)..=(j + 1).min(h - 1) {
                    for ii in i.saturating_sub(1)..=(i + 1).min(w - 1) {
                        let x = v[jj * w + ii];
                        if x.is_finite() {
                            s += x;
                            n += 1.0;
                        }
                    }
                }
                if n > 0.0 {
                    fresh.push((k, s / n));
                }
            }
        }
        if fresh.is_empty() {
            break;
        }
        for (k, x) in fresh {
            v[k] = x;
        }
    }
}

/// Grow (`grow` true) or shrink a mask by one cell, `times` times.
fn morph(m: &mut Vec<bool>, w: usize, h: usize, grow: bool, times: usize) {
    for _ in 0..times {
        let src = m.clone();
        for j in 0..h {
            for i in 0..w {
                let mut any = !grow;
                for (di, dj) in [(-1i32, 0i32), (1, 0), (0, -1), (0, 1)] {
                    let (ii, jj) = (i as i32 + di, j as i32 + dj);
                    let v = ii >= 0 && jj >= 0 && (ii as usize) < w && (jj as usize) < h && src[jj as usize * w + ii as usize];
                    if grow { any |= v } else { any &= v }
                }
                m[j * w + i] = if grow { src[j * w + i] || any } else { src[j * w + i] && any };
            }
        }
    }
}

/// How far each cell is from the nearest one outside the mask (in cells, by a 3-4 chamfer;
/// the grid's border counts as outside).
fn distance_inside(m: &[bool], w: usize, h: usize) -> Vec<f32> {
    let big = 1e9f32;
    let mut d: Vec<f32> = m.iter().map(|&x| if x { big } else { 0.0 }).collect();
    let get = |d: &Vec<f32>, i: i64, j: i64| if i < 0 || j < 0 || i >= w as i64 || j >= h as i64 { 0.0 } else { d[j as usize * w + i as usize] };
    for j in 0..h as i64 {
        for i in 0..w as i64 {
            let k = j as usize * w + i as usize;
            let v = d[k].min(get(&d, i - 1, j) + 3.0).min(get(&d, i, j - 1) + 3.0).min(get(&d, i - 1, j - 1) + 4.0).min(get(&d, i + 1, j - 1) + 4.0);
            d[k] = v;
        }
    }
    for j in (0..h as i64).rev() {
        for i in (0..w as i64).rev() {
            let k = j as usize * w + i as usize;
            let v = d[k].min(get(&d, i + 1, j) + 3.0).min(get(&d, i, j + 1) + 3.0).min(get(&d, i + 1, j + 1) + 4.0).min(get(&d, i - 1, j + 1) + 4.0);
            d[k] = v;
        }
    }
    d.iter().map(|v| v / 3.0).collect()
}

/// The surface brought to the terrain's spacing, holes filled, with the weights `lay` asks.
pub fn coarse(s: &Surface, lay: &Lay) -> Coarse {
    let step = tile_size() / (TERRAIN_SAMPLES - 1) as f64;
    let origin = (s.origin / step).floor() * step;
    let far = s.far();
    let w = ((far.x - origin.x) / step).ceil() as usize + 1;
    let h = ((far.y - origin.y) / step).ceil() as usize + 1;
    let ground = terrain_ground(s);
    let mut sum = vec![0f64; w * h];
    let mut cnt = vec![0u32; w * h];
    let mut seen = vec![false; w * h];
    // (each fine cell into the sample nearest its middle: the mean of a box a sample wide)
    for j in 0..s.h {
        for i in 0..s.w {
            let k = j * s.w + i;
            let g = ground[k];
            let measured = g.is_finite() || s.top[k].is_finite();
            if !measured {
                continue;
            }
            let p = s.origin + (DVec2::new(i as f64, j as f64) + 0.5) * s.cell;
            let q = ((p - origin) / step).round();
            let c = q.y as usize * w + q.x as usize;
            seen[c] = true;
            if g.is_finite() {
                sum[c] += g as f64;
                cnt[c] += 1;
            }
        }
    }
    let mut height: Vec<f32> = (0..w * h).map(|c| if cnt[c] > 0 { (sum[c] / cnt[c] as f64) as f32 + lay.offset } else { f32::NAN }).collect();
    // (small gaps in what was measured closed: a pond, a glass roof that sent nothing back)
    morph(&mut seen, w, h, true, 3);
    morph(&mut seen, w, h, false, 3);
    fill(&mut height, &seen, w, h);
    let inside: Vec<bool> = (0..w * h).map(|c| seen[c] && height[c].is_finite()).collect();
    let weight = if lay.blend {
        let d = distance_inside(&inside, w, h);
        let cells = (lay.blend_width / step).max(1.0) as f32;
        d.iter().map(|d| (d / cells).clamp(0.0, 1.0)).collect()
    } else {
        inside.iter().map(|&x| if x { 1.0 } else { 0.0 }).collect()
    };
    Coarse { origin, step, w, h, height, weight }
}

/// The coarse heights written into the map's tiles, one undo step. Gives back the tiles
/// changed.
pub fn apply(doc: &mut Document, hist: &mut History, c: &Coarse) -> usize {
    let lo = c.origin;
    let hi = c.origin + DVec2::new((c.w - 1) as f64, (c.h - 1) as f64) * c.step;
    let keys: Vec<TileKey> = doc
        .tiles
        .keys()
        .copied()
        .filter(|k| {
            let o = tile_origin(*k);
            o.x <= hi.x && o.y <= hi.y && o.x + tile_size() >= lo.x && o.y + tile_size() >= lo.y
        })
        .collect();
    // (only tiles some sample of which changes)
    let touched: Vec<TileKey> = keys
        .into_iter()
        .filter(|k| {
            let t = &doc.tiles[k];
            let s = t.terrain.samples();
            let sp = tile_size() / (s - 1).max(1) as f64;
            let org = tile_origin(*k);
            (0..s * s).any(|n| c.at(org + DVec2::new((n % s) as f64, (n / s) as f64) * sp).is_some_and(|i| c.weight[i] > 0.0))
        })
        .collect();
    if touched.is_empty() {
        return 0;
    }
    hist.begin(tr("Import LiDAR", "Импорт LiDAR"));
    for k in &touched {
        hist.touch_tile(doc, *k);
        let t = doc.tiles.get_mut(k).unwrap();
        let s = t.terrain.samples();
        let sp = tile_size() / (s - 1).max(1) as f64;
        let org = tile_origin(*k);
        for j in 0..s {
            for i in 0..s {
                let Some(ci) = c.at(org + DVec2::new(i as f64, j as f64) * sp) else { continue };
                let wgt = c.weight[ci];
                if wgt <= 0.0 || !c.height[ci].is_finite() {
                    continue;
                }
                let h = &mut t.terrain.heights[j * s + i];
                *h = *h * (1.0 - wgt) + c.height[ci] * wgt;
            }
        }
        t.touch_terrain();
    }
    hist.commit();
    touched.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lidar_terrain_written_with_holes_filled() {
        let _grid = crate::doc::one_map();
        let mut doc = crate::selection::tests::flat_map(2);
        let ts = tile_size();
        // a surface over the first tile's middle: a slope rising east, a "building" hole
        let mut s = Surface::new(DVec2::new(ts * 0.25, ts * 0.25), 1.0, (ts * 0.5) as usize, (ts * 0.5) as usize);
        s.classified = true;
        for j in 0..s.h {
            for i in 0..s.w {
                let k = j * s.w + i;
                let hole = (60..80).contains(&i) && (60..80).contains(&j);
                if hole {
                    s.top[k] = 30.0;
                } else {
                    s.ground[k] = 10.0 + i as f32 * 0.1;
                }
            }
        }
        let mut hist = History::default();
        let c = coarse(&s, &Lay::default());
        let n = apply(&mut doc, &mut hist, &c);
        assert!(n >= 1);
        let k = crate::doc::tile_of(DVec2::new(ts * 0.5, ts * 0.5));
        let t = &doc.tiles[&k];
        // inside: the slope (the sample's box mean), the hole filled near the slope's height there
        let at = |p: DVec2| {
            let l = p - tile_origin(k);
            t.height_at(l.x, l.y)
        };
        let mid = DVec2::new(ts * 0.25 + 40.0, ts * 0.25 + 40.0);
        assert!((at(mid) - (10.0 + 40.0 * 0.1)).abs() < 0.5, "{}", at(mid));
        let hole = DVec2::new(ts * 0.25 + 70.0, ts * 0.25 + 70.0);
        assert!((at(hole) - (10.0 + 70.0 * 0.1)).abs() < 1.0, "{}", at(hole));
        // outside the cloud: the flat map's ground as it was
        let before = crate::selection::tests::flat_map(2);
        let out = DVec2::new(ts * 0.05, ts * 0.05);
        let l = out - tile_origin(k);
        assert_eq!(t.height_at(l.x, l.y), before.tiles[&k].height_at(l.x, l.y));
        // one undo step
        assert!(hist.can_undo());
    }

    #[test]
    fn lidar_blend_ramps_in_from_the_edge() {
        let mut m = vec![true; 25 * 25];
        for i in 0..25 {
            m[i] = false;
        }
        let d = distance_inside(&m, 25, 25);
        assert_eq!(d[0], 0.0);
        assert!((d[5 * 25 + 12] - 5.0).abs() < 0.01);
    }
}
