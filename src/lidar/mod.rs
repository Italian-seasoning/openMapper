//! LiDAR import (Terrain tool, Map menu): a point cloud (LAS / LAZ, text, or a GeoTIFF
//! elevation raster) laid on the map as its ground, the way Train Sim World's editor takes
//! one. The ground points are kept (class 2, or the lowest of each cell when the cloud is
//! not classified), placed on the map by the cloud's coordinate system and the map's place
//! on the Earth (or put where the view is), gathered into a fine surface, and the terrain's
//! samples are set from it in one undo step: in place of the ground, or blended into it at
//! the edges. The fine surface is kept for the road fitting ([`crate::lidar_fit`]).

pub mod crs;
pub mod las;
pub mod source;
pub mod surface;
pub mod terrain;
pub mod utm;

use glam::DVec2;

pub use crs::Crs;
pub use source::Info;
pub use surface::Surface;

use crate::geo::Georef;

/// One point of a cloud, in the cloud's own coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
    pub z: f64,
    pub intensity: u16,
    /// The ASPRS class: 2 ground, 7 and 18 noise, 9 water, 3 to 5 vegetation, 6 buildings.
    pub class: u8,
}

/// ASPRS classes worth naming.
pub fn class_name(c: u8) -> String {
    use crate::i18n::tr;
    match c {
        0 => tr("never classified", "не классифицировано").into(),
        1 => tr("unclassified", "без класса").into(),
        2 => tr("ground", "земля").into(),
        3 => tr("low vegetation", "низкая растительность").into(),
        4 => tr("medium vegetation", "средняя растительность").into(),
        5 => tr("high vegetation", "высокая растительность").into(),
        6 => tr("building", "здания").into(),
        7 => tr("noise", "шум").into(),
        9 => tr("water", "вода").into(),
        10 => tr("rail", "рельсы").into(),
        11 => tr("road surface", "дорожное покрытие").into(),
        17 => tr("bridge deck", "настил моста").into(),
        18 => tr("high noise", "сильный шум").into(),
        c => format!("{} {c}", tr("class", "класс")),
    }
}

/// The group a class counts in for a cell's main class.
fn group(c: u8) -> usize {
    match c {
        2 => 0,
        3 => 1,
        4 | 5 => 2,
        6 => 3,
        9 => 4,
        _ => 5,
    }
}

/// The class each group is named by.
const GROUP_CLASS: [u8; 6] = [2, 3, 5, 6, 9, 1];

/// Noise, never anything on the ground.
fn noise(c: u8) -> bool {
    c == 7 || c == 18
}

/// Where the cloud goes on the map.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Placement {
    /// By its coordinate system and the map's place on the Earth.
    Geo { crs: Crs, georef: Georef },
    /// Its middle (`from`, in its own units) on a world point; its axes are the map's.
    At { from: DVec2, to: DVec2 },
}

/// A smooth map from a cloud's coordinates to the world, sampled on a lattice over the cloud
/// and interpolated between (exact at the nodes, within millimetres between them over the
/// few kilometres a cloud spans), so millions of points cost a lookup each.
pub struct Warp {
    lo: DVec2,
    step: DVec2,
    nx: usize,
    ny: usize,
    nodes: Vec<DVec2>,
}

impl Warp {
    /// Lattice over `lo..hi`, `f` giving a node's world place (None: outside what it maps).
    pub fn build(lo: DVec2, hi: DVec2, f: &dyn Fn(DVec2) -> Option<DVec2>) -> Option<Warp> {
        let span = (hi - lo).max(DVec2::splat(1e-9));
        // (a node every 50 m or so, at least 2 and at most 256 a side)
        let n = |s: f64, metric: f64| ((s / metric).ceil() as usize + 1).clamp(2, 256);
        let unit = if span.x < 5.0 && span.y < 5.0 { 0.0005 } else { 50.0 };
        let (nx, ny) = (n(span.x, unit), n(span.y, unit));
        let step = DVec2::new(span.x / (nx - 1) as f64, span.y / (ny - 1) as f64);
        let mut nodes = Vec::with_capacity(nx * ny);
        for j in 0..ny {
            for i in 0..nx {
                nodes.push(f(lo + DVec2::new(i as f64, j as f64) * step)?);
            }
        }
        Some(Warp { lo, step, nx, ny, nodes })
    }

    /// The world place of a point of the cloud (extrapolated past the lattice's edge).
    pub fn apply(&self, p: DVec2) -> DVec2 {
        let q = (p - self.lo) / self.step;
        let i = (q.x.floor() as isize).clamp(0, self.nx as isize - 2) as usize;
        let j = (q.y.floor() as isize).clamp(0, self.ny as isize - 2) as usize;
        let (u, v) = (q.x - i as f64, q.y - j as f64);
        let n = |a: usize, b: usize| self.nodes[b * self.nx + a];
        let bottom = n(i, j) * (1.0 - u) + n(i + 1, j) * u;
        let top = n(i, j + 1) * (1.0 - u) + n(i + 1, j + 1) * u;
        bottom * (1.0 - v) + top * v
    }
}

impl Placement {
    /// The warp over a cloud's extent.
    pub fn warp(&self, lo: DVec2, hi: DVec2) -> Option<Warp> {
        match *self {
            Placement::Geo { crs, georef } => Warp::build(lo, hi, &|p| crs.lat_lon(p).map(|(la, lo)| georef.world(la, lo))),
            Placement::At { from, to } => Warp::build(lo, hi, &|p| Some(p - from + to)),
        }
    }
}

/// How the cloud is gathered.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gather {
    /// The fine surface's cell (m).
    pub cell: f64,
    /// Only class 2 makes the ground (when the cloud has classes).
    pub ground_only: bool,
    /// The most cells the surface may have (a bigger area gets a coarser cell).
    pub max_cells: usize,
}

impl Default for Gather {
    fn default() -> Self {
        Gather { cell: 0.5, ground_only: true, max_cells: 36_000_000 }
    }
}

/// The world rectangle the clouds cover once placed.
pub fn world_extent(infos: &[Info], warps: &[Warp]) -> Option<(DVec2, DVec2)> {
    let mut lo = DVec2::splat(f64::MAX);
    let mut hi = DVec2::splat(f64::MIN);
    for (info, w) in infos.iter().zip(warps) {
        let (a, b) = (DVec2::new(info.min[0], info.min[1]), DVec2::new(info.max[0], info.max[1]));
        for t in 0..=8 {
            let f = t as f64 / 8.0;
            for p in [DVec2::new(a.x + (b.x - a.x) * f, a.y), DVec2::new(a.x + (b.x - a.x) * f, b.y), DVec2::new(a.x, a.y + (b.y - a.y) * f), DVec2::new(b.x, a.y + (b.y - a.y) * f)] {
                let q = w.apply(p);
                lo = lo.min(q);
                hi = hi.max(q);
            }
        }
    }
    (lo.x < hi.x && lo.y < hi.y).then_some((lo, hi))
}

/// The clouds gathered into a surface over `clip` (the world rectangle of the map's tiles):
/// each cell's ground (the mean of its ground points, or its lowest point), its strength and
/// its highest other return. Heights are as measured; `progress` counts points read.
pub fn gather(infos: &[Info], place: &Placement, clip: (DVec2, DVec2), g: Gather, progress: &std::sync::atomic::AtomicU64) -> anyhow::Result<Surface> {
    use std::sync::atomic::Ordering;
    let mut warps = Vec::new();
    for i in infos {
        warps.push(place.warp(DVec2::new(i.min[0], i.min[1]), DVec2::new(i.max[0], i.max[1])).ok_or_else(|| anyhow::anyhow!("{}", crate::i18n::tr("the cloud cannot be placed on the map", "облако нельзя поставить на карту")))?);
    }
    let Some((lo, hi)) = world_extent(infos, &warps) else { anyhow::bail!("{}", crate::i18n::tr("the cloud is empty", "облако пустое")) };
    let (lo, hi) = (lo.max(clip.0), hi.min(clip.1));
    if lo.x >= hi.x || lo.y >= hi.y {
        anyhow::bail!("{}", crate::i18n::tr("the cloud lies outside the map's tiles", "облако лежит вне тайлов карты"));
    }
    let area = (hi - lo).x * (hi - lo).y;
    let cell = g.cell.max((area / g.max_cells as f64).sqrt()).max(0.05);
    // (the grid on whole multiples of the cell, so later imports share it)
    let lo = (lo / cell).floor() * cell;
    let w = ((hi.x - lo.x) / cell).ceil() as usize;
    let h = ((hi.y - lo.y) / cell).ceil() as usize;
    let mut s = Surface::new(lo, cell, w, h);
    let classified = infos.iter().any(|i| i.classified());
    let by_class = classified && g.ground_only;
    s.classified = by_class;
    let n = w * h;
    let mut gcount = vec![0u16; n];
    let mut isum = vec![0f32; n];
    let mut icount = vec![0u16; n];
    // (the returns of each cell by group: ground, low vegetation, tall vegetation, building,
    // water, other; counted to 255)
    let mut groups = vec![[0u8; 6]; n];
    for (info, warp) in infos.iter().zip(&warps) {
        let mut read = 0u64;
        source::each_point(info, &mut |p| {
            read += 1;
            if read % 100_000 == 0 {
                progress.fetch_add(100_000, Ordering::Relaxed);
            }
            if noise(p.class) {
                return true;
            }
            let q = warp.apply(DVec2::new(p.x, p.y));
            let Some(k) = s.index(q) else { return true };
            let z = p.z as f32;
            let gi = group(p.class);
            groups[k][gi] = groups[k][gi].saturating_add(1);
            let ground = if by_class { p.class == 2 } else { true };
            if ground {
                if by_class {
                    // (the mean of the cell's ground points)
                    let c = gcount[k].saturating_add(1);
                    let g0 = if gcount[k] == 0 { 0.0 } else { s.ground[k] };
                    s.ground[k] = g0 + (z - g0) / c as f32;
                    gcount[k] = c;
                } else if !(s.ground[k] <= z) {
                    s.ground[k] = z;
                }
                if icount[k] < u16::MAX {
                    isum[k] += p.intensity as f32;
                    icount[k] += 1;
                }
            }
            if !ground || !by_class {
                if !(s.top[k] >= z) {
                    s.top[k] = z;
                }
            }
            true
        })?;
    }
    for k in 0..n {
        if classified && let Some((gi, _)) = groups[k].iter().enumerate().filter(|(_, c)| **c > 0).max_by_key(|(_, c)| **c) {
            s.class[k] = GROUP_CLASS[gi];
        }
        if icount[k] > 0 {
            s.intensity[k] = ((isum[k] / icount[k] as f32).round() as u32).clamp(1, u16::MAX as u32) as u16;
        }
        // (the lowest point of the cell is the ground: its highest is "top" only when it stands
        // clear of it)
        if !by_class && s.top[k].is_finite() && s.ground[k].is_finite() && s.top[k] - s.ground[k] < 0.25 {
            s.top[k] = f32::NAN;
        }
    }
    Ok(s)
}

/// Where clouds go on a map: by their shared coordinate system on the map's place on the
/// Earth when both are known, else their middle on `fallback` (world metres).
#[allow(dead_code)] // (the API the OpenStreetMap map maker builds on)
pub fn placement_for(infos: &[Info], georef: Option<Georef>, fallback: DVec2) -> Placement {
    let crs = infos.first().map(|i| i.crs).filter(|c| infos.iter().all(|i| i.crs == *c)).unwrap_or(Crs::Unknown);
    if let Some(georef) = georef && crs.lat_lon(DVec2::ZERO).is_some() {
        return Placement::Geo { crs, georef };
    }
    let lo = infos.iter().fold(DVec2::splat(f64::MAX), |a, i| a.min(DVec2::new(i.min[0], i.min[1])));
    let hi = infos.iter().fold(DVec2::splat(f64::MIN), |a, i| a.max(DVec2::new(i.max[0], i.max[1])));
    Placement::At { from: (lo + hi) / 2.0, to: fallback }
}

/// Files (LAS, LAZ, XYZ, GeoTIFF) read into a surface over `clip` (world metres), placed as
/// [`placement_for`] says, heights lowered by `base` (None: as measured). The one call for
/// code that wants the ground without the import window (an OpenStreetMap map maker).
#[allow(dead_code)] // (the API the OpenStreetMap map maker builds on)
pub fn load(paths: &[std::path::PathBuf], georef: Option<Georef>, fallback: DVec2, clip: (DVec2, DVec2), g: Gather, base: Option<f32>) -> anyhow::Result<Surface> {
    let infos = paths.iter().map(|p| source::scan(p)).collect::<anyhow::Result<Vec<_>>>()?;
    let place = placement_for(&infos, georef, fallback);
    let mut s = gather(&infos, &place, clip, g, &std::sync::atomic::AtomicU64::new(0))?;
    if let Some(b) = base {
        lower(&mut s, b);
    }
    Ok(s)
}

/// Take `base` off every height of the surface.
pub fn lower(s: &mut Surface, base: f32) {
    for v in s.ground.iter_mut().chain(s.top.iter_mut()) {
        *v -= base;
    }
    s.base += base;
}

/// The height a whole metre below most of the ground: the base a map without one gets.
pub fn natural_base(s: &Surface) -> f32 {
    let mut v: Vec<f32> = s.ground.iter().copied().filter(|v| v.is_finite()).collect();
    if v.is_empty() {
        return 0.0;
    }
    let k = v.len() / 50;
    let (_, x, _) = v.select_nth_unstable_by(k, |a, b| a.total_cmp(b));
    x.floor()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lidar_warp_places_utm_points_on_a_world_map() {
        // a map whose anchor tile's middle is a point in Berlin
        let a = crate::geo::Anchor::new([0, 0], 52.516_275, 13.377_704);
        let georef = Georef::local(&a, 300.0);
        let crs = Crs::Utm { zone: 33, north: true, prefixed: false };
        let (e0, n0) = utm::forward(52.516_275, 13.377_704, 33, true);
        let place = Placement::Geo { crs, georef };
        let w = place.warp(DVec2::new(e0 - 1000.0, n0 - 1000.0), DVec2::new(e0 + 1000.0, n0 + 1000.0)).unwrap();
        let mid = w.apply(DVec2::new(e0, n0));
        assert!((mid - DVec2::new(150.0, 150.0)).length() < 0.01, "{mid}");
        // 500 m east and 300 m north in UTM is as far on the map (UTM's scale differs from
        // true metres by a few parts in ten thousand; its grid is turned against true north
        // by the convergence, here about 1.3°)
        let q = w.apply(DVec2::new(e0 + 500.0, n0 + 300.0)) - mid;
        assert!((q.length() - 583.1).abs() < 1.0, "{q}");
        let turn = q.y.atan2(q.x).to_degrees() - 300f64.atan2(500.0).to_degrees();
        assert!(turn > 1.0 && turn < 1.6, "{turn}");
        // and between the lattice's nodes it is what the exact transform says
        let p = DVec2::new(e0 + 333.3, n0 - 777.7);
        let (la, lo) = crs.lat_lon(p).unwrap();
        assert!((w.apply(p) - georef.world(la, lo)).length() < 0.005);
    }

    #[test]
    fn lidar_gather_keeps_ground_and_tops() {
        let dir = std::env::temp_dir().join(format!("openmapper-lidar-gather-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("g.xyz");
        // ground at 10 m with a car on it at (5, 5)
        let mut text = String::new();
        for i in 0..20 {
            for j in 0..20 {
                text += &format!("{} {} 10.0 100 2\n", i as f64 * 0.5 + 0.25, j as f64 * 0.5 + 0.25);
            }
        }
        text += "5.1 5.1 11.6 30 1\n";
        std::fs::write(&p, text).unwrap();
        let info = source::scan(&p).unwrap();
        let place = Placement::At { from: DVec2::ZERO, to: DVec2::new(100.0, 200.0) };
        let progress = std::sync::atomic::AtomicU64::new(0);
        let s = gather(&[info], &place, (DVec2::splat(-1e6), DVec2::splat(1e6)), Gather::default(), &progress).unwrap();
        assert!(s.classified);
        assert_eq!(s.ground_at(DVec2::new(101.0, 201.0)), Some(10.0));
        assert_eq!(s.top_at(DVec2::new(105.1, 205.1)), Some(11.6));
        assert_eq!(s.intensity_at(DVec2::new(101.0, 201.0)), Some(100));
        assert_eq!(s.class_at(DVec2::new(101.0, 201.0)), Some(2));
        assert!((s.height_above_ground_at(DVec2::new(105.1, 205.1)).unwrap() - 1.6).abs() < 1e-4);
        assert_eq!(s.height_above_ground_at(DVec2::new(101.0, 201.0)), None);
        // the one-call loader, centred on a point
        let l = load(&[p.clone()], None, DVec2::new(1000.0, 1000.0), (DVec2::splat(-1e6), DVec2::splat(1e6)), Gather::default(), Some(10.0)).unwrap();
        assert_eq!(l.ground_at(DVec2::new(1000.0, 1000.0)), Some(0.0));
        let _ = std::fs::remove_dir_all(dir);
    }
}
