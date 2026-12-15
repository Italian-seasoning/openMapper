//! Which road type a road should have, read off the LiDAR surface: cross-sections across the
//! road every few metres find the carriageway (flat asphalt between two kerbs, the steps of
//! 6 to 30 cm the kerbstones make, or where the asphalt's strength of return ends) and the
//! footways beyond them; the median over the road gives its roadway width, lanes, footways
//! and how far its middle lies off the spline. The road types of the catalogue are measured
//! the same way from their `.sli` cross-sections and ranked by how well they match.

use std::collections::HashMap;
use std::sync::Mutex;

use glam::DVec2;
use omsi_geometry::SplineCurve;

use crate::doc::{tile_origin, Document, TileKey};
use crate::lidar::Surface;
use crate::library::{Category, Kind, Library};
use crate::sli::Sli;

/// A lane's width the lane count is read with (m).
pub const LANE: f64 = 3.25;
/// How far across the road a section looks each way (m).
const HALF: f64 = 16.0;
/// The steps a kerb makes (m).
const KERB_MIN: f32 = 0.06;
const KERB_MAX: f32 = 0.32;
/// The narrowest footway that counts (m).
const FOOT_MIN: f64 = 0.6;

/// How one edge of the roadway was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EdgeKind {
    /// A kerb's step up.
    Kerb,
    /// A step too big for a kerb (a wall), or one down (a ditch).
    Step,
    /// The asphalt ends without a step (its strength of return changes, or the slope does).
    Soft,
}

/// One cross-section's reading: the roadway's edges across (m, right positive) and the
/// footway beyond each kerb.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cut {
    pub left: (f64, EdgeKind),
    pub right: (f64, EdgeKind),
    pub foot_left: Option<f64>,
    pub foot_right: Option<f64>,
}

/// A road as measured.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    pub roadway: f64,
    pub lanes: u8,
    /// The footways (None: no kerb with a footway on that side).
    pub foot_left: Option<f64>,
    pub foot_right: Option<f64>,
    /// How far the roadway's middle lies right of the spline (m).
    pub centre: f64,
    /// The share of the sections with a kerb on both sides (0..1).
    pub kerbs: f64,
    pub sections: usize,
}

impl Measured {
    /// "roadway 7.4 m, 2 lanes, footways 2.1 / 1.8 m"
    pub fn describe(&self) -> String {
        use crate::i18n::tr;
        let f = |v: Option<f64>| v.map(|v| format!("{v:.1}")).unwrap_or_else(|| "–".into());
        let mut s = format!("{} {:.1} m, {} {}", tr("roadway", "проезжая часть"), self.roadway, self.lanes, if self.lanes == 1 { tr("lane", "полоса") } else { tr("lanes", "полосы") });
        if self.foot_left.is_some() || self.foot_right.is_some() {
            s += &format!(", {} {} / {} m", tr("footways", "тротуары"), f(self.foot_left), f(self.foot_right));
        }
        s
    }
}

/// The surface along one line across: heights (gaps under cars filled), returns' strength.
struct Line {
    step: f64,
    /// Index of the spline's line (x = 0).
    zero: usize,
    h: Vec<f32>,
    int: Vec<f32>,
}

impl Line {
    fn x(&self, i: usize) -> f64 {
        (i as f64 - self.zero as f64) * self.step
    }
}

fn median(v: &mut [f32]) -> Option<f32> {
    let n = v.len();
    if n == 0 {
        return None;
    }
    v.sort_unstable_by(|a, b| a.total_cmp(b));
    Some(if n % 2 == 1 { v[n / 2] } else { (v[n / 2 - 1] + v[n / 2]) / 2.0 })
}

fn median64(v: &mut [f64]) -> Option<f64> {
    let n = v.len();
    if n == 0 {
        return None;
    }
    let (_, m, _) = v.select_nth_unstable_by(n / 2, |a, b| a.total_cmp(b));
    Some(*m)
}

/// Read the surface along `at + right * x` for x in -HALF..HALF.
fn line(s: &Surface, at: DVec2, right: DVec2) -> Line {
    let step = s.cell.max(0.2);
    let n = (HALF / step).round() as usize;
    let mut h = Vec::with_capacity(2 * n + 1);
    let mut int = Vec::with_capacity(2 * n + 1);
    for k in 0..=2 * n {
        let p = at + right * ((k as f64 - n as f64) * step);
        h.push(s.ground_at(p).unwrap_or(f32::NAN));
        int.push(s.intensity_at(p).map(|v| v as f32).unwrap_or(f32::NAN));
    }
    // (spikes off: a car roof or a bin read as the lowest point of an unclassified cloud)
    let win = (3.0 / step).round() as usize;
    let mut buf = Vec::new();
    let raw = h.clone();
    for i in 0..h.len() {
        buf.clear();
        buf.extend(raw[i.saturating_sub(win)..(i + win + 1).min(raw.len())].iter().copied().filter(|v| v.is_finite()));
        if let Some(m) = median(&mut buf) && raw[i] - m > 0.4 {
            h[i] = f32::NAN;
        }
    }
    // (gaps up to 3 m bridged straight: the ground hidden under a parked car)
    let gap = (3.0 / step).round() as usize;
    let mut i = 0;
    while i < h.len() {
        if h[i].is_finite() {
            i += 1;
            continue;
        }
        let start = i;
        while i < h.len() && !h[i].is_finite() {
            i += 1;
        }
        if start > 0 && i < h.len() && i - start <= gap {
            let (a, b) = (h[start - 1], h[i]);
            if (a - b).abs() < 0.05 {
                for (t, k) in (start..i).enumerate() {
                    h[k] = a + (b - a) * (t + 1) as f32 / (i - start + 1) as f32;
                }
            }
        }
    }
    Line { step, zero: n, h, int }
}

/// The edge of the roadway going one way (`dir` +1 right, -1 left) from `from`, and the
/// footway beyond a kerb.
fn walk(l: &Line, from: usize, dir: i64, asphalt: Option<(f32, f32)>) -> Option<((f64, EdgeKind), Option<f64>)> {
    let n = l.h.len() as i64;
    let at = |i: i64| if i >= 0 && i < n { l.h[i as usize] } else { f32::NAN };
    let w = (0.5 / l.step).ceil().max(2.0) as i64;
    let gap = (3.0 / l.step) as i64;
    // the ground behind cell i: its last w measured cells (passing over a gap under a car)
    let before = |i: i64| {
        let mut v: Vec<f32> = Vec::new();
        let mut j = i - dir;
        while v.len() < w as usize && (j - i).abs() <= gap + w {
            let x = at(j);
            if x.is_finite() {
                v.push(x);
            }
            j -= dir;
        }
        median(&mut v)
    };
    // the ground from cell i on: its next w cells, all measured
    let after = |i: i64| {
        let mut v: Vec<f32> = (0..w).map(|k| at(i + dir * k)).collect();
        if v.iter().any(|x| !x.is_finite()) { None } else { median(&mut v) }
    };
    let mut off_band = 0;
    let mut i = from as i64 + dir;
    while i > w && i < n - w - 1 {
        // the step between the half metre before this cell and the half metre after it
        let (Some(b), Some(a)) = (before(i), after(i)) else {
            if (i - from as i64).abs() > gap && (0..gap).all(|k| !at(i - dir * k).is_finite()) {
                return None;
            }
            i += dir;
            continue;
        };
        let jump = a - b;
        let after_v = a;
        if jump >= KERB_MIN {
            // (the kerb's face: where the step is steepest within the next half metre)
            let mut best = (jump, i);
            for k in 1..w {
                let j = i + dir * k;
                if let (Some(b), Some(a)) = (before(j), after(j)) && a - b > best.0 {
                    best = (a - b, j);
                }
            }
            let (jump, k) = best;
            let edge = l.x(k as usize) - dir as f64 * l.step * 0.5;
            if jump > KERB_MAX {
                return Some(((edge, EdgeKind::Step), None));
            }
            // the footway: on at the raised level until the next step or the end of the flat
            let level = after(k).unwrap_or(after_v);
            let mut j = k + dir;
            let mut last = k;
            while j > 0 && j < n - 1 {
                let v = at(j);
                if !v.is_finite() || (v - level).abs() > 0.12 || (v - at(j - dir)).abs() > 0.05 {
                    break;
                }
                last = j;
                j += dir;
                if ((j - k).abs() as f64) * l.step > 8.0 {
                    break;
                }
            }
            let foot = ((last - k).abs() as f64 + 1.0) * l.step;
            return Some(((edge, EdgeKind::Kerb), (foot >= FOOT_MIN).then_some(foot)));
        }
        if jump <= -KERB_MIN {
            return Some(((l.x(i as usize) - dir as f64 * l.step * 0.5, EdgeKind::Step), None));
        }
        // the asphalt's band of returns left for a metre: its edge without a kerb
        if let Some((lo, hi)) = asphalt {
            let v = l.int[i as usize];
            if v.is_finite() && (v < lo || v > hi) {
                off_band += 1;
                if off_band as f64 * l.step >= 1.0 {
                    let first = i - dir * (off_band - 1);
                    return Some(((l.x(first as usize) - dir as f64 * l.step * 0.5, EdgeKind::Soft), None));
                }
            } else {
                off_band = 0;
            }
        }
        i += dir;
    }
    None
}

/// One cross-section at `at`, the road running along `dir`.
pub fn cut(s: &Surface, at: DVec2, dir: DVec2) -> Option<Cut> {
    let right = DVec2::new(dir.y, -dir.x);
    let l = line(s, at, right);
    // start on the asphalt nearest the line (within 2 m)
    let reach = (2.0 / l.step) as usize;
    let start = (0..=reach).flat_map(|d| [l.zero + d, l.zero.saturating_sub(d)]).find(|&i| l.h.get(i).is_some_and(|v| v.is_finite()))?;
    // the asphalt's band of returns, from the 3 m round the start
    let r = (1.5 / l.step) as usize;
    let mut ints: Vec<f32> = l.int[start.saturating_sub(r)..(start + r + 1).min(l.int.len())].iter().copied().filter(|v| v.is_finite()).collect();
    let asphalt = median(&mut ints).map(|m| {
        let mut dev: Vec<f32> = ints.iter().map(|v| (v - m).abs()).collect();
        let mad = median(&mut dev).unwrap_or(0.0);
        let band = (m * 0.35).max(mad * 4.0).max(4.0);
        (m - band, m + band)
    });
    let (left, foot_left) = walk(&l, start, -1, asphalt)?;
    let (right, foot_right) = walk(&l, start, 1, asphalt)?;
    (right.0 - left.0 > 2.0).then_some(Cut { left, right, foot_left, foot_right })
}

/// A road measured along a curve: a section every 3 m, the first and last 3 m left out
/// (a junction's mouth is wider). None when too few sections read.
pub fn measure(s: &Surface, c: &SplineCurve) -> Option<Measured> {
    let len = c.length;
    let n = ((len - 6.0) / 3.0).floor().max(0.0) as usize + 1;
    let mut cuts = Vec::new();
    for k in 0..n {
        let d = if len <= 6.0 { len / 2.0 } else { 3.0 + k as f64 * 3.0 };
        let p = c.point_at(d);
        if let Some(x) = cut(s, DVec2::new(p.x, p.y), SplineCurve::dir(c.heading_at(d))) {
            cuts.push(x);
        }
    }
    summarise(&cuts)
}

/// The median road of the sections.
pub fn summarise(cuts: &[Cut]) -> Option<Measured> {
    if cuts.len() < 3 {
        return None;
    }
    // (where kerbs were found on both sides, those sections; else all)
    let both: Vec<&Cut> = cuts.iter().filter(|c| c.left.1 == EdgeKind::Kerb && c.right.1 == EdgeKind::Kerb).collect();
    let use_: Vec<&Cut> = if both.len() * 3 >= cuts.len() && both.len() >= 3 { both.clone() } else { cuts.iter().collect() };
    let roadway = median64(&mut use_.iter().map(|c| c.right.0 - c.left.0).collect::<Vec<_>>())?;
    let centre = median64(&mut use_.iter().map(|c| (c.right.0 + c.left.0) / 2.0).collect::<Vec<_>>())?;
    let side = |f: &dyn Fn(&Cut) -> (EdgeKind, Option<f64>)| {
        let kerbs: Vec<Option<f64>> = cuts.iter().map(f).filter(|(k, _)| *k == EdgeKind::Kerb).map(|(_, v)| v).collect();
        let mut with: Vec<f64> = kerbs.iter().flatten().copied().collect();
        (kerbs.len() * 2 >= cuts.len() && with.len() * 2 >= kerbs.len()).then(|| median64(&mut with)).flatten()
    };
    let foot_left = side(&|c| (c.left.1, c.foot_left));
    let foot_right = side(&|c| (c.right.1, c.foot_right));
    Some(Measured {
        roadway,
        lanes: ((roadway / LANE).round() as u8).max(1),
        foot_left,
        foot_right,
        centre,
        kerbs: both.len() as f64 / cuts.len() as f64,
        sections: cuts.len(),
    })
}

/// A road type's cross-section as the fit compares it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TypeProfile {
    pub roadway: f64,
    /// The roadway's middle across (m, right of the spline).
    pub centre: f64,
    pub lanes: u8,
    pub foot_left: f64,
    pub foot_right: f64,
}

/// A `.sli`'s roadway (between the outer car lanes' level faces), lanes and footways (the
/// raised faces beyond it). None for a type with no car lanes.
pub fn profile_of(s: &Sli) -> Option<TypeProfile> {
    let cars: Vec<_> = s.paths.iter().filter(|p| p.kind == 0).collect();
    if cars.is_empty() {
        return None;
    }
    let road_h = cars.iter().map(|p| p.h).sum::<f64>() / cars.len() as f64;
    let left = crate::road_kinds::roadway_edge(s, false);
    let right = crate::road_kinds::roadway_edge(s, true);
    if right - left < 2.0 {
        return None;
    }
    let raised = || s.profiles.iter().flat_map(|p| p.pts.iter()).filter(|q| q.h >= road_h + 0.05);
    let foot_right = raised().filter(|q| q.x > right + 0.01).map(|q| q.x - right).fold(0.0, f64::max);
    let foot_left = raised().filter(|q| q.x < left - 0.01).map(|q| left - q.x).fold(0.0, f64::max);
    Some(TypeProfile { roadway: right - left, centre: (left + right) / 2.0, lanes: cars.len().min(255) as u8, foot_left, foot_right })
}

static PROFILES: Mutex<Option<HashMap<String, Option<TypeProfile>>>> = Mutex::new(None);

/// A road type's profile by the path a map names it with (read once, kept).
pub fn profile(rel: &str) -> Option<TypeProfile> {
    let key = rel.to_ascii_lowercase();
    let mut g = PROFILES.lock().unwrap_or_else(|e| e.into_inner());
    let map = g.get_or_insert_with(HashMap::new);
    if let Some(p) = map.get(&key) {
        return *p;
    }
    let p = omsi_cfg::find_in_roots(rel).and_then(|(_, path)| std::fs::read(path).ok()).and_then(|b| profile_of(&Sli::from_bytes(&b)));
    map.insert(key, p);
    p
}

/// Remember a profile without reading a file (tests).
#[cfg(test)]
pub fn set_profile(rel: &str, p: Option<TypeProfile>) {
    PROFILES.lock().unwrap().get_or_insert_with(HashMap::new).insert(rel.to_ascii_lowercase(), p);
}

/// How far a type is from what was measured: metres of difference, weighted (lower fits
/// better). `mirror`: the spline is mirrored, so the type's sides swap.
pub fn score(m: &Measured, p: &TypeProfile, mirror: bool) -> f64 {
    let (fl, fr, c) = if mirror { (p.foot_right, p.foot_left, -p.centre) } else { (p.foot_left, p.foot_right, p.centre) };
    let dw = (m.roadway - p.roadway).abs();
    let df = (m.foot_left.unwrap_or(0.0) - fl).abs() + (m.foot_right.unwrap_or(0.0) - fr).abs();
    let dl = (m.lanes as f64 - p.lanes as f64).abs();
    let dc = (m.centre - c).abs();
    dw + 0.4 * df + 0.3 * dl + 0.5 * dc
}

/// A road type that might fit.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub rel: String,
    pub name: String,
    pub score: f64,
    pub profile: TypeProfile,
}

/// The catalogue's road types ranked by fit, best first (at most `n`).
pub fn rank(m: &Measured, lib: &Library, mirror: bool, n: usize) -> Vec<Candidate> {
    let mut out: Vec<Candidate> = lib
        .assets
        .iter()
        .filter(|a| a.kind == Kind::Spline && a.category == Category::Roads)
        .filter_map(|a| profile(&a.rel).map(|p| Candidate { rel: a.rel.clone(), name: a.name.clone(), score: score(m, &p, mirror), profile: p }))
        .collect();
    out.sort_by(|a, b| a.score.total_cmp(&b.score).then_with(|| a.name.cmp(&b.name)));
    out.truncate(n);
    out
}

/// What the fit says of one road.
#[derive(Debug, Clone, PartialEq)]
pub struct Suggestion {
    pub tile: TileKey,
    pub id: i64,
    pub current: String,
    pub measured: Measured,
    /// The current type's score (None: its cross-section is not known).
    pub current_score: Option<f64>,
    pub best: Vec<Candidate>,
}

impl Suggestion {
    /// The best fit is clearly better than the type the road has.
    pub fn mismatch(&self) -> bool {
        let Some(b) = self.best.first() else { return false };
        if b.rel.eq_ignore_ascii_case(&self.current) {
            return false;
        }
        self.current_score.is_none_or(|c| b.score + 0.5 < c)
    }
}

/// The fit for one road on the map (None: not a road, or the surface does not cover it).
pub fn suggest(doc: &Document, lib: &Library, s: &Surface, k: TileKey, id: i64) -> Option<Suggestion> {
    let sp = doc.spline(k, id)?;
    let a = lib.find(&sp.file);
    if a.is_some_and(|a| a.category != Category::Roads) {
        return None;
    }
    let c = SplineCurve::from_map(sp, tile_origin(k));
    let mid = c.point_at(c.length / 2.0);
    if !s.covers(DVec2::new(mid.x, mid.y)) {
        return None;
    }
    let m = measure(s, &c)?;
    let best = rank(&m, lib, sp.mirror, 6);
    let current_score = profile(&sp.file).map(|p| score(&m, &p, sp.mirror));
    Some(Suggestion { tile: k, id, current: sp.file.clone(), measured: m, current_score, best })
}

/// Every road on the map the surface covers, with its fit.
pub fn suggest_all(doc: &Document, lib: &Library, s: &Surface) -> Vec<Suggestion> {
    let lo = s.origin;
    let hi = s.far();
    let mut out = Vec::new();
    for (k, t) in &doc.tiles {
        let o = tile_origin(*k);
        let ts = crate::doc::tile_size();
        if o.x > hi.x || o.y > hi.y || o.x + ts < lo.x || o.y + ts < lo.y {
            continue;
        }
        for sp in t.tile.splines.iter().filter(|s| !s.deleted) {
            if let Some(x) = suggest(doc, lib, s, *k, sp.id) {
                out.push(x);
            }
        }
    }
    out.sort_by_key(|s| (s.tile, s.id));
    out
}

/// Give roads other types, one undo step.
pub fn retype(doc: &mut Document, hist: &mut crate::history::History, changes: &[(TileKey, i64, String)]) {
    if changes.is_empty() {
        return;
    }
    hist.begin(crate::i18n::tr("Road type from LiDAR", "Тип дороги по LiDAR"));
    for (k, id, file) in changes {
        hist.touch_tile(doc, *k);
        if let Some(t) = doc.tiles.get_mut(k) {
            if let Some(sp) = t.tile.splines.iter_mut().find(|x| x.id == *id) {
                sp.file = file.clone();
            }
            t.touch_content();
        }
    }
    hist.commit();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A street running north along x = 0 on a 0.25 m surface: a 7 m roadway (cambered,
    /// darker), kerbs of 14 cm, a 2 m footway on the right and 1.6 m on the left, then a
    /// garden wall 0.5 m up; a parked car on the right edge.
    fn street(centre: f64) -> Surface {
        let cell = 0.25;
        let mut s = Surface::new(DVec2::new(-20.0, -10.0), cell, 160, 320);
        s.classified = true;
        for j in 0..s.h {
            for i in 0..s.w {
                let x = s.origin.x + (i as f64 + 0.5) * cell - centre;
                let k = j * s.w + i;
                let (h, int) = if x.abs() <= 3.5 {
                    (10.0 - 0.02 * x.abs(), 22.0)
                } else if (3.5..=5.5).contains(&x) || (-5.1..=-3.5).contains(&x) {
                    (10.14, 48.0)
                } else {
                    (10.64, 80.0)
                };
                s.ground[k] = h as f32;
                s.intensity[k] = int as u16;
            }
        }
        // the car: no ground under it, its roof as top
        for j in 100..118 {
            for i in 0..s.w {
                let x = s.origin.x + (i as f64 + 0.5) * cell - centre;
                if (1.6..3.4).contains(&x) {
                    s.ground[j * s.w + i] = f32::NAN;
                    s.top[j * s.w + i] = 11.5;
                }
            }
        }
        s
    }

    fn north_curve(len: f64) -> SplineCurve {
        let sp = omsi_map::MapSpline { pos: [0.0, 0.0, 10.0], heading: 0.0, length: len, ..Default::default() };
        SplineCurve::from_map(&sp, DVec2::ZERO)
    }

    #[test]
    fn lidar_fit_finds_kerbs_and_footways() {
        let s = street(0.0);
        let c = cut(&s, DVec2::new(0.0, 20.0), DVec2::new(0.0, 1.0)).unwrap();
        assert_eq!((c.left.1, c.right.1), (EdgeKind::Kerb, EdgeKind::Kerb));
        assert!((c.left.0 + 3.5).abs() < 0.3 && (c.right.0 - 3.5).abs() < 0.3, "{c:?}");
        let m = measure(&s, &north_curve(60.0)).unwrap();
        assert!((m.roadway - 7.0).abs() < 0.4, "{m:?}");
        assert_eq!(m.lanes, 2);
        assert!((m.foot_right.unwrap() - 2.0).abs() < 0.4, "{m:?}");
        assert!((m.foot_left.unwrap() - 1.6).abs() < 0.4, "{m:?}");
        assert!(m.centre.abs() < 0.3);
        assert!(m.kerbs > 0.8);
    }

    #[test]
    fn lidar_fit_reads_an_off_centre_road_and_a_soft_edge() {
        // the spline drawn 2 m left of the road's middle
        let s = street(2.0);
        let m = measure(&s, &north_curve(60.0)).unwrap();
        assert!((m.centre - 2.0).abs() < 0.3, "{m:?}");
        // a country road: no kerbs, grass (brighter) at the same height beyond the asphalt
        let mut g = street(0.0);
        for j in 0..g.h {
            for i in 0..g.w {
                let x = g.origin.x + (i as f64 + 0.5) * g.cell;
                let k = j * g.w + i;
                g.ground[k] = 10.0;
                g.top[k] = f32::NAN;
                g.intensity[k] = if x.abs() <= 3.0 { 20 } else { 70 };
            }
        }
        let m = measure(&g, &north_curve(60.0)).unwrap();
        assert!((m.roadway - 6.0).abs() < 0.4, "{m:?}");
        assert_eq!((m.foot_left, m.foot_right), (None, None));
        assert!(m.kerbs < 0.1);
    }

    #[test]
    fn lidar_fit_ranks_road_types() {
        let lib = crate::library::roads_for_tests(&[("Splines\\lidar_t\\narrow.sli", 4.0), ("Splines\\lidar_t\\street.sli", 6.0), ("Splines\\lidar_t\\wide.sli", 9.0)]);
        set_profile("Splines\\lidar_t\\narrow.sli", Some(TypeProfile { roadway: 5.5, centre: 0.0, lanes: 2, foot_left: 1.5, foot_right: 1.5 }));
        set_profile("Splines\\lidar_t\\street.sli", Some(TypeProfile { roadway: 7.0, centre: 0.0, lanes: 2, foot_left: 1.75, foot_right: 2.0 }));
        set_profile("Splines\\lidar_t\\wide.sli", Some(TypeProfile { roadway: 12.0, centre: 0.0, lanes: 4, foot_left: 3.0, foot_right: 3.0 }));
        let m = measure(&street(0.0), &north_curve(60.0)).unwrap();
        let r = rank(&m, &lib, false, 3);
        assert_eq!(r[0].rel, "Splines\\lidar_t\\street.sli");
        assert_eq!(r[2].rel, "Splines\\lidar_t\\wide.sli");
        // mirrored, a type with its footways the other way round fits that way round
        let lop = TypeProfile { roadway: 7.0, centre: 0.0, lanes: 2, foot_left: 2.0, foot_right: 1.6 };
        assert!(score(&m, &lop, true) < score(&m, &lop, false));
    }

    #[test]
    fn lidar_fit_reads_a_sli_profile() {
        let text = "[texture]\nasphalt.bmp\n\n[profile]\n0\n\n[profilepnt]\n-3.5\n0\n0\n0\n\n[profilepnt]\n3.5\n0\n1\n0\n\n[profile]\n0\n\n[profilepnt]\n3.5\n0.15\n0\n0\n\n[profilepnt]\n5.5\n0.15\n1\n0\n\n[profile]\n0\n\n[profilepnt]\n-5\n0.15\n0\n0\n\n[profilepnt]\n-3.5\n0.15\n1\n0\n\n[path]\n0\n1.75\n0\n3.5\n0\n\n[path]\n0\n-1.75\n0\n3.5\n1\n";
        let p = profile_of(&Sli::parse(text)).unwrap();
        assert!((p.roadway - 7.0).abs() < 1e-6, "{p:?}");
        assert_eq!(p.lanes, 2);
        assert!((p.foot_right - 2.0).abs() < 1e-6 && (p.foot_left - 1.5).abs() < 1e-6, "{p:?}");
    }
}
