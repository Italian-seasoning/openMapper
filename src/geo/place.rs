//! Placing a plain map precisely: a point of the map put at a latitude and longitude
//! pasted from elsewhere, the whole map nudged by metres, and the turn and the scale fitted
//! from two points whose places on the Earth are known.

use glam::DVec2;

use super::{Anchor, Georef};

impl Anchor {
    pub fn new(tile: [i32; 2], lat: f64, lon: f64) -> Anchor {
        Anchor { tile, lat, lon, rotation: 0.0, scale: 1.0 }
    }

    /// The same placement moved so that world point `p` lies at (`lat`, `lon`) (`ts`: the
    /// tile's side, m). The anchor moves by what `p` misses, a few times over: the mapping is
    /// near enough flat over a map for that to settle at once.
    pub fn pinned(&self, ts: f64, p: DVec2, lat: f64, lon: f64) -> Anchor {
        let mut a = *self;
        for _ in 0..8 {
            let g = Georef::local(&a, ts);
            let miss = g.world(lat, lon) - p;
            if miss.length() < 1e-6 {
                break;
            }
            let at = DVec2::new(a.tile[0] as f64 + 0.5, a.tile[1] as f64 + 0.5) * ts;
            (a.lat, a.lon) = g.lat_lon(at + miss);
        }
        a
    }

    /// The same placement moved over the Earth by `north` and `east` metres.
    pub fn nudged(&self, north: f64, east: f64) -> Anchor {
        let (lat, lon) = Georef::Local { at: DVec2::ZERO, lat: self.lat, lon: self.lon, rot: 0.0 }.lat_lon(DVec2::new(east, north));
        Anchor { lat, lon, ..*self }
    }

    /// The turn and the scale that put two world points at their latitudes and longitudes
    /// (point, lat, lon), the first exactly there. None: the two lie on one another, on the
    /// map or on the Earth.
    pub fn fitted(&self, ts: f64, a: (DVec2, f64, f64), b: (DVec2, f64, f64)) -> Option<Anchor> {
        let ground = Georef::Local { at: DVec2::ZERO, lat: a.1, lon: a.2, rot: 0.0 }.world(b.1, b.2);
        let map = b.0 - a.0;
        if map.length() < 1.0 || ground.length() < 1.0 {
            return None;
        }
        // (the placement turns the map's vectors clockwise by its rotation onto the ground's)
        let rot = (map.y.atan2(map.x) - ground.y.atan2(ground.x)).to_degrees();
        let rotation = (rot + 180.0).rem_euclid(360.0) - 180.0;
        Some(Anchor { rotation, scale: ground.length() / map.length(), ..*self }.pinned(ts, a.0, a.1, a.2))
    }
}

/// One coordinate as written: decimal degrees, or degrees, minutes and seconds, with a
/// hemisphere letter (N, S, E, W, or the Russian С, Ю, В, З) or a minus sign.
fn coordinate(t: &str) -> Option<(f64, Option<char>)> {
    let mut hemi = None;
    let mut nums = Vec::new();
    let mut cur = String::new();
    let end = |cur: &mut String, nums: &mut Vec<f64>| -> Option<()> {
        if !cur.is_empty() {
            nums.push(cur.parse::<f64>().ok()?);
            cur.clear();
        }
        Some(())
    };
    for c in t.chars() {
        match c {
            '0'..='9' | '.' | '-' | '+' => cur.push(c),
            _ => {
                end(&mut cur, &mut nums)?;
                let h = match c {
                    'N' | 'n' | 'С' | 'с' => Some('N'),
                    'S' | 's' | 'Ю' | 'ю' => Some('S'),
                    'E' | 'e' | 'В' | 'в' => Some('E'),
                    'W' | 'w' | 'З' | 'з' => Some('W'),
                    _ => None,
                };
                if h.is_some() {
                    hemi = h;
                } else if c.is_alphabetic() {
                    return None;
                }
            }
        }
    }
    end(&mut cur, &mut nums)?;
    if nums.is_empty() || nums.len() > 3 {
        return None;
    }
    let (d, m, s) = (nums[0], nums.get(1).copied().unwrap_or(0.0), nums.get(2).copied().unwrap_or(0.0));
    if !(0.0..60.0).contains(&m) || !(0.0..60.0).contains(&s) {
        return None;
    }
    let v = d.abs() + m / 60.0 + s / 3600.0;
    Some((if d < 0.0 || matches!(hemi, Some('S' | 'W')) { -v } else { v }, hemi))
}

/// A latitude and longitude as people paste them: "52.5354, 13.1996" (from a web map),
/// "52.5354 13.1996", "52°32'7.5\"N 13°11'58.7\"E", or longitude first when its letters say
/// so.
pub fn parse_lat_lon(s: &str) -> Option<(f64, f64)> {
    let s = s.trim().trim_matches(['(', ')', '[', ']']);
    let parts: Vec<String> = if s.contains([',', ';']) {
        s.split([',', ';']).map(str::to_string).collect()
    } else {
        // (without a comma: the words halved; degrees, minutes and seconds may be spaced)
        let w: Vec<&str> = s.split_whitespace().collect();
        if w.len() < 2 || w.len() % 2 != 0 {
            return None;
        }
        vec![w[..w.len() / 2].join(" "), w[w.len() / 2..].join(" ")]
    };
    let [a, b] = parts.as_slice() else { return None };
    let ((a, ha), (b, hb)) = (coordinate(a)?, coordinate(b)?);
    let (lat, lon) = if matches!(ha, Some('E' | 'W')) || matches!(hb, Some('N' | 'S')) { (b, a) } else { (a, b) };
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon)).then_some((lat, lon))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spandau() -> Anchor {
        Anchor::new([0, 0], 52.535_41, 13.199_64)
    }

    #[test]
    fn pasted_coordinates_are_read() {
        let near = |a: Option<(f64, f64)>, b: (f64, f64)| a.map(|a| (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6).unwrap_or(false);
        assert!(near(parse_lat_lon("52.535410, 13.199640"), (52.53541, 13.19964)));
        assert!(near(parse_lat_lon("  52.53541 13.19964 "), (52.53541, 13.19964)));
        assert!(near(parse_lat_lon("(-33.8568, 151.2153)"), (-33.8568, 151.2153)));
        assert!(near(parse_lat_lon("52°32'7.5\"N 13°11'58.7\"E"), (52.0 + 32.0 / 60.0 + 7.5 / 3600.0, 13.0 + 11.0 / 60.0 + 58.7 / 3600.0)));
        assert!(near(parse_lat_lon("13.19964 E, 52.53541 N"), (52.53541, 13.19964)));
        assert!(near(parse_lat_lon("55.75 С, 37.62 В"), (55.75, 37.62)));
        assert!(near(parse_lat_lon("33.85 S 151.21 E"), (-33.85, 151.21)));
        for bad in ["", "52.5", "hello, world", "95, 10", "52.5, 13.2, 7"] {
            assert_eq!(parse_lat_lon(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_point_is_pinned_where_it_belongs() {
        let ts = 300.0;
        let a = Anchor { rotation: 8.0, scale: 1.02, ..spandau() };
        let p = DVec2::new(-1700.0, 2300.0);
        let b = a.pinned(ts, p, 52.55, 13.17);
        let (la, lo) = Georef::local(&b, ts).lat_lon(p);
        assert!((la - 52.55).abs() < 1e-9 && (lo - 13.17).abs() < 1e-9, "{la} {lo}");
        assert_eq!((b.rotation, b.scale, b.tile), (a.rotation, a.scale, a.tile));
    }

    #[test]
    fn a_nudge_moves_the_map_by_its_metres() {
        let ts = 300.0;
        let a = Anchor { rotation: 30.0, ..spandau() };
        let b = a.nudged(12.0, -5.0);
        let p = DVec2::new(400.0, -200.0);
        let (la, lo) = Georef::local(&b, ts).lat_lon(p);
        // where p now lies, seen from where it lay: 12 m north, 5 m west
        let was = Georef::local(&a, ts).lat_lon(p);
        let moved = Georef::Local { at: DVec2::ZERO, lat: was.0, lon: was.1, rot: 0.0 }.world(la, lo);
        assert!((moved - DVec2::new(-5.0, 12.0)).length() < 0.01, "{moved}");
    }

    #[test]
    fn turn_and_scale_are_fitted_from_two_points() {
        let ts = 300.0;
        // a map drawn turned by 17° and 3 % too small: two of its points where they truly are
        let truth = Anchor { rotation: 17.0, scale: 1.03, ..spandau() };
        let g = Georef::local(&truth, ts);
        let (p, q) = (DVec2::new(-900.0, 300.0), DVec2::new(1400.0, 1250.0));
        let (pl, ql) = (g.lat_lon(p), g.lat_lon(q));
        let fit = spandau().fitted(ts, (p, pl.0, pl.1), (q, ql.0, ql.1)).unwrap();
        assert!((fit.rotation - 17.0).abs() < 1e-3 && (fit.scale - 1.03).abs() < 1e-4, "{fit:?}");
        let f = Georef::local(&fit, ts);
        for x in [p, q, DVec2::new(150.0, 150.0)] {
            let (a, b) = (f.lat_lon(x), g.lat_lon(x));
            let off = Georef::Local { at: DVec2::ZERO, lat: b.0, lon: b.1, rot: 0.0 }.world(a.0, a.1);
            assert!(off.length() < 0.05, "{x}: {off}");
        }
        assert!(spandau().fitted(ts, (p, pl.0, pl.1), (p, ql.0, ql.1)).is_none());
    }
}
