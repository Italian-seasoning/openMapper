//! Shapes the Terrain tool gives the ground beyond raising and lowering it: the slope limit
//! (ground steeper than an angle settles to it, the top giving earth to the foot as loose
//! ground does), stamps (a hill, a plateau, a crater or a grey picture pressed in with one
//! click) and embankments (a bed level with a road or a ramp, its sides going down or up to
//! the ground as it is at a set slope, as a road builder's fill and cutting do). Pure
//! functions over heights; the editor's side is in `editor/terrain_tools.rs`.

use std::collections::HashMap;
use std::path::PathBuf;

use glam::DVec2;

use crate::heightmap::Picture;
use crate::i18n::tr;
use crate::icons::Icon;

/// What a click of the Stamp mode presses into the ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StampShape {
    /// A round hill, highest in the middle (a hollow with a height below zero).
    Hill,
    /// A level top over half the brush, its sides easing to the ground round it: a mesa, a
    /// terrace, a level yard on a slope. The top is the height at the middle plus the stamp's.
    Plateau,
    /// A bowl with a raised rim (a pond's hollow, a quarry, a crater).
    Crater,
    /// A grey picture: white is the stamp's full height, black none.
    Picture,
}

impl StampShape {
    pub const ALL: [StampShape; 4] = [StampShape::Hill, StampShape::Plateau, StampShape::Crater, StampShape::Picture];

    pub fn label(self) -> &'static str {
        match self {
            StampShape::Hill => tr("Hill", "Холм"),
            StampShape::Plateau => tr("Plateau", "Плато"),
            StampShape::Crater => tr("Crater", "Кратер"),
            StampShape::Picture => tr("Picture", "Картинка"),
        }
    }

    pub fn help(self) -> &'static str {
        match self {
            StampShape::Hill => tr("A round hill as wide as the brush, highest in the middle; a height below zero makes a hollow", "Круглый холм шириной с кисть, выше всего в середине; высота ниже нуля даёт впадину"),
            StampShape::Plateau => tr("A level top over half the brush, its sides easing down to the ground: a terrace or a level yard on a slope. The top is the ground's height at the middle plus the stamp's height", "Ровная площадка на половину кисти, края плавно сходят к земле: терраса или ровный двор на склоне. Верх: высота земли в середине плюс высота штампа"),
            StampShape::Crater => tr("A bowl dug as deep as the height, with a raised rim round it (a pond's hollow, a quarry)", "Чаша глубиной с высоту штампа и приподнятый край вокруг (котлован пруда, карьер)"),
            StampShape::Picture => tr("A grey picture pressed into the ground, as wide as the brush: white is the full height, black none. Turn it with the angle", "Серая картинка, вдавленная в землю шириной с кисть: белое на полную высоту, чёрное без изменений. Поворачивается углом"),
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            StampShape::Hill => Icon::Terrain,
            StampShape::Plateau => Icon::Flatten,
            StampShape::Crater => Icon::Lower,
            StampShape::Picture => Icon::Image,
        }
    }
}

/// The settings of the Terrain tool's newer modes and options.
pub struct Settings {
    /// Slope limit: the steepest the ground may stand (degrees).
    pub slope_max: f32,
    pub stamp: StampShape,
    /// How high the stamp raises the ground at its fullest (m; below zero it digs).
    pub stamp_height: f32,
    /// The picture stamp's turn (degrees, anticlockwise).
    pub stamp_turn: f32,
    /// The picture of the picture stamp, read once.
    pub stamp_picture: Option<(PathBuf, Picture)>,
    /// A ramp and the ground along a spline get embankment sides at `embank_slope` instead of
    /// easing out over the brush's rim.
    pub embank: bool,
    /// The sides' slope (degrees).
    pub embank_slope: f32,
    /// The next click in the view takes the ground's height there for Flatten.
    pub picking_height: bool,
    /// Objects to ground.
    pub to_ground: crate::obj_ground::Settings,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            slope_max: 30.0,
            stamp: StampShape::Hill,
            stamp_height: 8.0,
            stamp_turn: 0.0,
            stamp_picture: None,
            embank: false,
            // (1 : 1.5, the usual side of a road's fill)
            embank_slope: 33.7,
            picking_height: false,
            to_ground: crate::obj_ground::Settings::default(),
        }
    }
}

fn smooth(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// How much of a round stamp's height it gives at `u` (0 its middle, 1 its rim), from -1
/// to 1. Nothing at the rim and beyond, so a stamp meets the ground round it smoothly.
pub fn round_profile(shape: StampShape, u: f64) -> f64 {
    if !(0.0..1.0).contains(&u) {
        return 0.0;
    }
    match shape {
        StampShape::Hill => 0.5 * (1.0 + (std::f64::consts::PI * u).cos()),
        StampShape::Plateau => {
            if u <= 0.5 {
                1.0
            } else {
                smooth(1.0 - (u - 0.5) / 0.5)
            }
        }
        StampShape::Crater => {
            const RIM: f64 = 0.72;
            let bowl = if u < RIM { -(1.0 - (u / RIM) * (u / RIM)).powi(2) } else { 0.0 };
            let lip = 0.35 * (-((u - RIM) / 0.14).powi(2)).exp();
            (bowl + lip) * smooth((1.0 - u) / 0.15)
        }
        StampShape::Picture => 0.0,
    }
}

/// How much of the stamp's height it gives at `p`, the stamp centred on `c` with radius `r`.
/// None outside it.
pub fn stamp_weight(set: &Settings, c: DVec2, r: f64, p: DVec2) -> Option<f64> {
    let d = p - c;
    if r <= 0.0 {
        return None;
    }
    if set.stamp != StampShape::Picture {
        let u = d.length() / r;
        return (u < 1.0).then(|| round_profile(set.stamp, u));
    }
    let (_, pic) = set.stamp_picture.as_ref()?;
    // (the picture fills the square the brush's circle is drawn in, turned with it)
    let (s, co) = (-(set.stamp_turn as f64).to_radians()).sin_cos();
    let l = DVec2::new(d.x * co - d.y * s, d.x * s + d.y * co) / r;
    if l.x.abs() > 1.0 || l.y.abs() > 1.0 {
        return None;
    }
    // (its edges eased, so a picture whose border is not black does not leave a cliff)
    let fade = smooth((1.0 - l.x.abs()).min(1.0 - l.y.abs()) / 0.08);
    Some(pic.at((l.x + 1.0) * 0.5, (1.0 - l.y) * 0.5) as f64 * fade)
}

/// The ground at `old` once the stamp has been pressed in with weight `f`: raised by `f` of
/// `height`, or (a plateau) brought `f` of the way to `top`.
pub fn stamped(shape: StampShape, old: f64, f: f64, height: f64, top: f64) -> f64 {
    match shape {
        StampShape::Plateau => old + (top - old) * f.clamp(0.0, 1.0),
        _ => old + height * f,
    }
}

/// Ground steeper than `max_rise` (metres per metre) eased towards it across a grid of
/// `w` × `h` heights `cell` metres apart, `passes` times; each sample moves as much as its
/// `weight` says (0 holds it). Earth goes from the higher sample of a pair to the lower, so
/// the ground's volume stays: the top of a cliff comes down as its foot comes up.
pub fn relax_slopes(z: &mut [f64], w: usize, h: usize, weight: &[f64], cell: f64, max_rise: f64, passes: usize) {
    let mut d = vec![0.0; z.len()];
    for _ in 0..passes {
        d.iter_mut().for_each(|x| *x = 0.0);
        let mut moved = false;
        for y in 0..h {
            for x in 0..w {
                let i = y * w + x;
                if weight[i] <= 0.0 {
                    continue;
                }
                // (each pair once: right, up, and the two diagonals ahead)
                for (dx, dy) in [(1i64, 0i64), (0, 1), (1, 1), (1, -1)] {
                    let (nx, ny) = (x as i64 + dx, y as i64 + dy);
                    if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                        continue;
                    }
                    let j = ny as usize * w + nx as usize;
                    let wt = weight[i].min(weight[j]);
                    if wt <= 0.0 {
                        continue;
                    }
                    let dist = if dx != 0 && dy != 0 { cell * std::f64::consts::SQRT_2 } else { cell };
                    let diff = z[i] - z[j];
                    let excess = diff.abs() - max_rise * dist;
                    if excess <= 0.0 {
                        continue;
                    }
                    // (half the excess would level the pair; a sample shares with up to eight
                    // neighbours at once, so an eighth of that keeps it from overshooting)
                    let m = excess * 0.5 * 0.125 * wt * diff.signum();
                    d[i] -= m;
                    d[j] += m;
                    moved = true;
                }
            }
        }
        if !moved {
            break;
        }
        for (a, b) in z.iter_mut().zip(&d) {
            *a += b;
        }
    }
}

/// The ground at a point `d` metres from an embankment's middle line, whose top is at `z` and
/// level within `core` of the line: the top itself there, and beyond it sides that fall or
/// climb at `rise` metres per metre until they meet the ground as it was (`old`).
pub fn embanked(old: f64, d: f64, z: f64, core: f64, rise: f64) -> f64 {
    if d <= core {
        return z;
    }
    let s = (d - core) * rise.max(0.0);
    old.clamp(z - s, z + s)
}

/// How far an embankment's sides may reach past its top: as far as sides at `rise` need to
/// climb or fall the most the top stands above or below the ground (`drop`), with 10 m to
/// spare for ground falling away beside it, and 30 m at least; within 5 to 1000 m.
pub fn embank_reach(rise: f64, drop: f64) -> f64 {
    ((drop.max(0.0) + 10.0).max(30.0) / rise.max(1e-3)).clamp(5.0, 1000.0)
}

/// The most the points' heights stand above or below the ground under them.
pub fn embank_drop(doc: &crate::doc::Document, pts: impl IntoIterator<Item = glam::DVec3>) -> f64 {
    pts.into_iter().map(|p| (p.z - doc.ground(p.truncate())).abs()).filter(|d| d.is_finite()).fold(0.0, f64::max)
}

/// Points along a middle line, each with its height, kept in buckets so the nearest one to a
/// ground sample is found without looking at all of them.
pub struct Line {
    pts: Vec<(DVec2, f64)>,
    buckets: HashMap<(i64, i64), Vec<u32>>,
    size: f64,
}

impl Line {
    pub fn new(pts: Vec<(DVec2, f64)>) -> Line {
        let size = 16.0;
        let mut buckets: HashMap<(i64, i64), Vec<u32>> = HashMap::new();
        for (i, (p, _)) in pts.iter().enumerate() {
            buckets.entry(((p.x / size).floor() as i64, (p.y / size).floor() as i64)).or_default().push(i as u32);
        }
        Line { pts, buckets, size }
    }

    pub fn is_empty(&self) -> bool {
        self.pts.is_empty()
    }

    /// The box round the points, grown by `pad`.
    pub fn bounds(&self, pad: f64) -> (DVec2, DVec2) {
        let (mut lo, mut hi) = (DVec2::splat(f64::MAX), DVec2::splat(f64::MIN));
        for (p, _) in &self.pts {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        (lo - DVec2::splat(pad), hi + DVec2::splat(pad))
    }

    /// The nearest point within `within` of `q`: its distance and its height.
    pub fn nearest(&self, q: DVec2, within: f64) -> Option<(f64, f64)> {
        let reach = (within / self.size).ceil() as i64;
        let (bx, by) = ((q.x / self.size).floor() as i64, (q.y / self.size).floor() as i64);
        let mut best: Option<(f64, f64)> = None;
        for j in by - reach..=by + reach {
            for i in bx - reach..=bx + reach {
                let Some(list) = self.buckets.get(&(i, j)) else { continue };
                for &k in list {
                    let (p, z) = self.pts[k as usize];
                    let d = (p - q).length();
                    if d <= within && best.map(|b| d < b.0).unwrap_or(true) {
                        best = Some((d, z));
                    }
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_stamps_meet_the_ground_at_their_rim() {
        for s in [StampShape::Hill, StampShape::Plateau, StampShape::Crater] {
            assert!(round_profile(s, 0.999).abs() < 0.02, "{s:?}");
            assert_eq!(round_profile(s, 1.0), 0.0);
            assert_eq!(round_profile(s, 1.5), 0.0);
        }
        assert!((round_profile(StampShape::Hill, 0.0) - 1.0).abs() < 1e-9);
        assert!((round_profile(StampShape::Plateau, 0.3) - 1.0).abs() < 1e-9);
        // (a crater is a bowl in the middle with a rim above the ground)
        assert!(round_profile(StampShape::Crater, 0.0) < -0.9);
        assert!(round_profile(StampShape::Crater, 0.72) > 0.3);
    }

    #[test]
    fn a_plateau_is_level_on_a_slope() {
        // ground climbing 10 % to the east; the plateau's top at 5 m
        let set = Settings { stamp: StampShape::Plateau, ..Default::default() };
        let c = DVec2::new(100.0, 100.0);
        for x in [90.0, 100.0, 108.0] {
            let p = DVec2::new(x, 100.0);
            let old = (x - 100.0) * 0.1;
            let f = stamp_weight(&set, c, 20.0, p).unwrap();
            assert!((stamped(StampShape::Plateau, old, f, 5.0, 5.0) - 5.0).abs() < 1e-9);
        }
    }

    #[test]
    fn a_picture_stamp_turns_with_its_angle() {
        // a picture white on its east half only
        let (w, h) = (8, 8);
        let v = (0..w * h).map(|i| if i % w >= w / 2 { 1.0 } else { 0.0 }).collect();
        let mut set = Settings { stamp: StampShape::Picture, ..Default::default() };
        set.stamp_picture = Some((PathBuf::new(), Picture { w, h, v, coarse: false }));
        let c = DVec2::ZERO;
        let east = DVec2::new(5.0, 0.0);
        let west = DVec2::new(-5.0, 0.0);
        assert!(stamp_weight(&set, c, 10.0, east).unwrap() > 0.9);
        assert!(stamp_weight(&set, c, 10.0, west).unwrap() < 0.1);
        // turned half round, the white half is in the west
        set.stamp_turn = 180.0;
        assert!(stamp_weight(&set, c, 10.0, east).unwrap() < 0.1);
        assert!(stamp_weight(&set, c, 10.0, west).unwrap() > 0.9);
        // outside the square, nothing
        assert!(stamp_weight(&set, c, 10.0, DVec2::new(11.0, 0.0)).is_none());
    }

    #[test]
    fn steep_ground_settles_to_the_slope_limit_and_keeps_its_volume() {
        // a cliff: 0 m west of x = 10, 20 m east of it, samples 5 m apart
        let (w, h, cell) = (21usize, 9usize, 5.0);
        let mut z: Vec<f64> = (0..w * h).map(|i| if i % w >= 10 { 20.0 } else { 0.0 }).collect();
        let before: f64 = z.iter().sum();
        // (the border held, the rest free)
        let weight: Vec<f64> = (0..w * h).map(|i| if i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1 { 0.0 } else { 1.0 }).collect();
        let rise = 30f64.to_radians().tan();
        relax_slopes(&mut z, w, h, &weight, cell, rise, 2000);
        let after: f64 = z.iter().sum();
        assert!((after - before).abs() < 1e-6, "volume {before} -> {after}");
        // along the middle row, no step between free neighbours is steeper than the limit
        let y = h / 2;
        for x in 1..w - 2 {
            let step = (z[y * w + x + 1] - z[y * w + x]).abs() / cell;
            assert!(step <= rise + 0.02, "x {x}: {step}");
        }
    }

    #[test]
    fn an_embankment_is_level_on_top_and_meets_the_ground_at_its_slope() {
        // a 6 m fill over flat ground at 0, the top 4 m either side, sides 1 : 2
        let rise = 0.5;
        assert_eq!(embanked(0.0, 3.0, 6.0, 4.0, rise), 6.0);
        assert!((embanked(0.0, 6.0, 6.0, 4.0, rise) - 5.0).abs() < 1e-9);
        // its foot is 12 m out from the top's edge; beyond it, the ground as it was
        assert!((embanked(0.0, 16.0, 6.0, 4.0, rise) - 0.0).abs() < 1e-9);
        assert_eq!(embanked(0.0, 30.0, 6.0, 4.0, rise), 0.0);
        // a cutting through a hill at 10 m: the sides climb back up to it
        assert!((embanked(10.0, 8.0, 6.0, 4.0, rise) - 8.0).abs() < 1e-9);
    }

    #[test]
    fn the_nearest_point_of_a_line_is_found_across_buckets() {
        let line = Line::new((0..100).map(|i| (DVec2::new(i as f64, 0.0), i as f64 * 0.1)).collect());
        let (d, z) = line.nearest(DVec2::new(50.2, 30.0), 40.0).unwrap();
        assert!((d - 30.0).abs() < 0.01 && (z - 5.0).abs() < 1e-9);
        assert!(line.nearest(DVec2::new(50.0, 60.0), 40.0).is_none());
    }
}
