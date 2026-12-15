//! The fine surface a LiDAR import leaves behind (a cell of a quarter to half a metre): the
//! ground's height, the strength of the return (asphalt, paint and grass differ) and the
//! highest return above the ground (cars, walls, trees). The road fitting reads kerbs and
//! widths from it. It is kept in `<map>/openMapper/lidar_surface.bin`, the map's own heights
//! (the base taken off), and the game never reads it.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context};
use glam::DVec2;

/// A world-aligned grid of cells, row 0 at the south.
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    /// The south-west corner of cell (0, 0) in world metres.
    pub origin: DVec2,
    pub cell: f64,
    pub w: usize,
    pub h: usize,
    /// The ground's height (NaN: no ground point).
    pub ground: Vec<f32>,
    /// The highest return that is not ground (NaN: none).
    pub top: Vec<f32>,
    /// The mean strength of the returns (0: none).
    pub intensity: Vec<u16>,
    /// What most of the cell's returns are: an ASPRS class standing for its group (2 ground,
    /// 3 low and 5 tall vegetation, 6 building, 9 water, 1 anything else; 0: no class read).
    pub class: Vec<u8>,
    /// The ground points were picked out by their class (not the lowest of each cell).
    pub classified: bool,
    /// The height taken off the measured heights (sea level to the map's).
    pub base: f32,
}

/// The file's name in the map's openMapper folder.
pub const FILE: &str = "lidar_surface.bin";
const MAGIC: &[u8; 8] = b"OMLIDAR1";
const NONE: u16 = u16::MAX;

/// Where a map keeps its surface.
pub fn path_of(map_dir: &Path) -> PathBuf {
    crate::geo::dir_of(map_dir).join(FILE)
}

impl Surface {
    pub fn new(origin: DVec2, cell: f64, w: usize, h: usize) -> Surface {
        Surface { origin, cell, w, h, ground: vec![f32::NAN; w * h], top: vec![f32::NAN; w * h], intensity: vec![0; w * h], class: vec![0; w * h], classified: false, base: 0.0 }
    }

    /// The cell a world point is in.
    pub fn index(&self, p: DVec2) -> Option<usize> {
        let q = (p - self.origin) / self.cell;
        if q.x < 0.0 || q.y < 0.0 {
            return None;
        }
        let (i, j) = (q.x as usize, q.y as usize);
        (i < self.w && j < self.h).then_some(j * self.w + i)
    }

    /// The north-east corner.
    pub fn far(&self) -> DVec2 {
        self.origin + DVec2::new(self.w as f64, self.h as f64) * self.cell
    }

    /// The ground's height at a world point (its cell's).
    pub fn ground_at(&self, p: DVec2) -> Option<f32> {
        self.index(p).map(|i| self.ground[i]).filter(|v| v.is_finite())
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn top_at(&self, p: DVec2) -> Option<f32> {
        self.index(p).map(|i| self.top[i]).filter(|v| v.is_finite())
    }

    /// How high what stands on the ground reaches above it (a car, a wall, a tree), if
    /// anything was measured above this cell's ground.
    #[allow(dead_code)] // (the API the OpenStreetMap map maker builds on)
    pub fn height_above_ground_at(&self, p: DVec2) -> Option<f32> {
        let i = self.index(p)?;
        let (g, t) = (self.ground[i], self.top[i]);
        (g.is_finite() && t.is_finite()).then(|| (t - g).max(0.0))
    }

    /// The cell's main class (see [`Surface::class`]).
    #[allow(dead_code)] // (the API the OpenStreetMap map maker builds on)
    pub fn class_at(&self, p: DVec2) -> Option<u8> {
        self.index(p).map(|i| self.class[i]).filter(|c| *c > 0)
    }

    /// The ground's height between the cells' middles (bilinear over the measured ones).
    #[allow(dead_code)] // (the API the OpenStreetMap map maker builds on)
    pub fn ground_smooth(&self, p: DVec2) -> Option<f32> {
        let q = (p - self.origin) / self.cell - 0.5;
        let (i0, j0) = (q.x.floor(), q.y.floor());
        let (u, v) = ((q.x - i0) as f32, (q.y - j0) as f32);
        let (mut s, mut wsum) = (0.0f32, 0.0f32);
        for (di, dj, w) in [(0.0, 0.0, (1.0 - u) * (1.0 - v)), (1.0, 0.0, u * (1.0 - v)), (0.0, 1.0, (1.0 - u) * v), (1.0, 1.0, u * v)] {
            let (i, j) = (i0 + di, j0 + dj);
            if i < 0.0 || j < 0.0 || i as usize >= self.w || j as usize >= self.h {
                continue;
            }
            let g = self.ground[j as usize * self.w + i as usize];
            if g.is_finite() && w > 0.0 {
                s += g * w;
                wsum += w;
            }
        }
        if wsum > 1e-6 { Some(s / wsum) } else { self.ground_at(p) }
    }

    pub fn intensity_at(&self, p: DVec2) -> Option<u16> {
        self.index(p).map(|i| self.intensity[i]).filter(|v| *v > 0)
    }

    /// Has measured ground at (or right beside) a point.
    pub fn covers(&self, p: DVec2) -> bool {
        self.ground_at(p).is_some()
    }

    /// How many cells have ground.
    pub fn filled(&self) -> usize {
        self.ground.iter().filter(|v| v.is_finite()).count()
    }

    /// Written compactly: the heights as centimetre steps above the lowest, deflated.
    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        let (lo, hi) = self.ground.iter().chain(&self.top).filter(|v| v.is_finite()).fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
        let (lo, hi) = if lo > hi { (0.0, 0.0) } else { (lo, hi) };
        let step = ((hi - lo) / 65_000.0).max(0.01);
        let q = |v: f32| if v.is_finite() { (((v - lo) / step).round() as i64).clamp(0, NONE as i64 - 1) as u16 } else { NONE };
        let mut head = Vec::new();
        head.extend_from_slice(MAGIC);
        head.extend_from_slice(&self.origin.x.to_le_bytes());
        head.extend_from_slice(&self.origin.y.to_le_bytes());
        head.extend_from_slice(&self.cell.to_le_bytes());
        head.extend_from_slice(&(self.w as u32).to_le_bytes());
        head.extend_from_slice(&(self.h as u32).to_le_bytes());
        head.extend_from_slice(&lo.to_le_bytes());
        head.extend_from_slice(&step.to_le_bytes());
        head.extend_from_slice(&self.base.to_le_bytes());
        head.push(self.classified as u8);
        let mut z = flate2::write::DeflateEncoder::new(head, flate2::Compression::fast());
        let mut buf = Vec::with_capacity(self.w * 2);
        for layer in 0..4 {
            for row in 0..self.h {
                buf.clear();
                for i in row * self.w..(row + 1) * self.w {
                    let v = match layer {
                        0 => q(self.ground[i]),
                        1 => q(self.top[i]),
                        2 => self.intensity[i],
                        _ => self.class[i] as u16,
                    };
                    buf.extend_from_slice(&v.to_le_bytes());
                }
                z.write_all(&buf)?;
            }
        }
        let bytes = z.finish()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        crate::doc::safe::write_atomic(path, &bytes)?;
        Ok(())
    }

    pub fn load(path: &Path) -> anyhow::Result<Surface> {
        let bytes = std::fs::read(path)?;
        const HEAD: usize = 8 + 8 * 3 + 4 * 2 + 4 * 3 + 1;
        if bytes.len() < HEAD || &bytes[..8] != MAGIC {
            bail!("not an openMapper LiDAR surface");
        }
        let f64_at = |o: usize| f64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
        let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let f32_at = |o: usize| f32::from_le_bytes(bytes[o..o + 4].try_into().unwrap());
        let origin = DVec2::new(f64_at(8), f64_at(16));
        let cell = f64_at(24);
        let (w, h) = (u32_at(32) as usize, u32_at(36) as usize);
        let (lo, step, base) = (f32_at(40), f32_at(44), f32_at(48));
        let classified = bytes[52] != 0;
        if w.checked_mul(h).is_none_or(|n| n > 400_000_000) || !(cell > 0.0) {
            bail!("a surface of a size that cannot be");
        }
        let mut raw = Vec::with_capacity(w * h * 6);
        flate2::read::DeflateDecoder::new(&bytes[HEAD..]).read_to_end(&mut raw).context("the surface's cells")?;
        if raw.len() < w * h * 6 {
            bail!("the surface's file is cut short");
        }
        let at = |k: usize| u16::from_le_bytes([raw[k * 2], raw[k * 2 + 1]]);
        let n = w * h;
        let dq = |v: u16| if v == NONE { f32::NAN } else { lo + v as f32 * step };
        Ok(Surface {
            origin,
            cell,
            w,
            h,
            ground: (0..n).map(|i| dq(at(i))).collect(),
            top: (0..n).map(|i| dq(at(n + i))).collect(),
            intensity: (0..n).map(|i| at(2 * n + i)).collect(),
            // (a file of an earlier openMapper has no classes)
            class: if raw.len() >= n * 8 { (0..n).map(|i| at(3 * n + i) as u8).collect() } else { vec![0; n] },
            classified,
            base,
        })
    }

    /// This surface with `new` laid over it (where `new` has anything), when the two share a
    /// cell size and a grid and the union is not too big; else just `new`.
    pub fn merged(&self, new: &Surface, max_cells: usize) -> Surface {
        let same_grid = (self.cell - new.cell).abs() < 1e-9 && {
            let d = (new.origin - self.origin) / self.cell;
            (d.x - d.x.round()).abs() < 1e-6 && (d.y - d.y.round()).abs() < 1e-6
        };
        if !same_grid {
            return new.clone();
        }
        let lo = self.origin.min(new.origin);
        let hi = self.far().max(new.far());
        let w = ((hi.x - lo.x) / self.cell).round() as usize;
        let h = ((hi.y - lo.y) / self.cell).round() as usize;
        if w * h > max_cells {
            return new.clone();
        }
        let mut out = Surface::new(lo, self.cell, w, h);
        out.classified = new.classified;
        out.base = new.base;
        for s in [self, new] {
            let di = ((s.origin.x - lo.x) / s.cell).round() as usize;
            let dj = ((s.origin.y - lo.y) / s.cell).round() as usize;
            for j in 0..s.h {
                for i in 0..s.w {
                    let a = j * s.w + i;
                    if !s.ground[a].is_finite() && !s.top[a].is_finite() {
                        continue;
                    }
                    let b = (j + dj) * w + i + di;
                    out.ground[b] = s.ground[a];
                    out.top[b] = s.top[a];
                    out.intensity[b] = s.intensity[a];
                    out.class[b] = s.class[a];
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lidar_surface_saves_and_loads() {
        let mut s = Surface::new(DVec2::new(100.0, -50.0), 0.5, 7, 5);
        for i in 0..35 {
            if i % 4 != 0 {
                s.ground[i] = 20.0 + i as f32 * 0.137;
            }
            if i % 5 == 0 {
                s.top[i] = 25.5;
            }
            s.intensity[i] = i as u16 * 100;
            s.class[i] = (i % 7) as u8;
        }
        s.classified = true;
        s.base = 312.0;
        let dir = std::env::temp_dir().join(format!("openmapper-lidar-surface-{}", std::process::id()));
        let p = dir.join(FILE);
        s.save(&p).unwrap();
        let b = Surface::load(&p).unwrap();
        assert_eq!((b.w, b.h, b.origin, b.cell, b.classified, b.base), (7, 5, s.origin, 0.5, true, 312.0));
        for i in 0..35 {
            assert_eq!(b.ground[i].is_finite(), s.ground[i].is_finite());
            if s.ground[i].is_finite() {
                assert!((b.ground[i] - s.ground[i]).abs() < 0.006);
            }
            assert_eq!(b.intensity[i], s.intensity[i]);
            assert_eq!(b.class[i], s.class[i]);
        }
        assert_eq!(b.ground_at(DVec2::new(100.6, -49.9)), Some(b.ground[1]));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lidar_surfaces_merge_on_one_grid() {
        let mut a = Surface::new(DVec2::ZERO, 1.0, 2, 2);
        a.ground = vec![1.0; 4];
        let mut b = Surface::new(DVec2::new(1.0, 1.0), 1.0, 2, 2);
        b.ground = vec![2.0; 4];
        let m = a.merged(&b, 1000);
        assert_eq!((m.w, m.h), (3, 3));
        assert_eq!(m.ground_at(DVec2::new(0.5, 0.5)), Some(1.0));
        assert_eq!(m.ground_at(DVec2::new(1.5, 1.5)), Some(2.0));
        assert_eq!(m.ground_at(DVec2::new(2.5, 0.5)), None);
    }
}
