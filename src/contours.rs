//! Contour lines over the terrain (the topology view): lines of one height every few metres,
//! drawn by the terrain's shader from the height of each point, so they cost nothing while
//! off and follow a terrain edit at once. The spacing follows the zoom and the map's height
//! range, or is fixed between 0.25 and 10 m; every fifth line is drawn thicker, and the
//! ground can be coloured by height under them.

use std::cell::RefCell;
use std::collections::HashMap;

use crate::camera::Camera;
use crate::doc::{Document, TileKey};

/// The finest and the coarsest spacing (m).
pub const FINEST: f64 = 0.25;
pub const COARSEST: f64 = 10.0;
/// The spacing a fixed spacing starts at (m).
pub const DEFAULT: f64 = 1.0;
/// Every this many lines one is drawn thicker, with its height.
pub const MAJOR: i64 = 5;
/// Heights spanning less than this are flat: no lines (m).
pub const FLAT: f64 = 0.1;
/// How far apart the lines of a typical slope should lie on the screen at least (pixels).
pub const LINE_GAP: f64 = 16.0;
/// The spacings the automatic one picks from (m).
pub const STEPS: [f64; 7] = [0.25, 0.5, 1.0, 2.0, 2.5, 5.0, 10.0];

/// A fixed spacing kept between the finest and the coarsest.
pub fn clamp_spacing(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(FINEST, COARSEST)
    } else {
        DEFAULT
    }
}

/// The heights are too even for lines.
pub fn is_flat(lo: f64, hi: f64) -> bool {
    !(hi - lo >= FLAT)
}

/// The automatic spacing: the finest step whose lines lie `LINE_GAP` pixels apart on a
/// typical slope at this zoom (metres a pixel), but no coarser than leaves the height range
/// four lines. The typical slope is guessed from the range (a range of 30 m is a gentle
/// 1 % over a 3 km map).
pub fn pick_spacing(m_per_px: f64, span: f64) -> f64 {
    if !(m_per_px > 0.0) || is_flat(0.0, span) {
        return DEFAULT;
    }
    let slope = (span / 3000.0).clamp(0.005, 0.05);
    let wanted = LINE_GAP * m_per_px * slope;
    let chosen = STEPS.iter().copied().find(|s| *s >= wanted).unwrap_or(COARSEST);
    let coarsest = STEPS.iter().copied().filter(|s| *s <= span / 4.0).last().unwrap_or(FINEST);
    chosen.min(coarsest)
}

/// The line at this height is a thick one (its height a whole number of thick spacings): the
/// terrain shader's rule, written out here to be tested.
#[cfg(test)]
fn is_major(height: f64, spacing: f64) -> bool {
    let n = (height / spacing).round() as i64;
    n.rem_euclid(MAJOR) == 0
}

/// A height as a line's label says it (as fine as the spacing needs).
pub fn label(height: f64, spacing: f64) -> String {
    let step = spacing * MAJOR as f64;
    if step.fract().abs() < 1e-6 {
        format!("{height:.0} m")
    } else if (step * 10.0).fract().abs() < 1e-6 {
        format!("{height:.1} m")
    } else {
        format!("{height:.2} m")
    }
}

/// What the user chose, and the map's height range kept from frame to frame.
pub struct Contours {
    pub on: bool,
    /// The spacing follows the zoom and the terrain; else `spacing`.
    pub auto: bool,
    pub spacing: f64,
    /// The ground coloured by height under the lines.
    pub band: bool,
    /// Each tile's lowest and highest height, with the terrain revision they were taken at.
    ranges: RefCell<HashMap<TileKey, (u64, f32, f32)>>,
    /// The view's height in pixels (for the zoom), from the last frame drawn.
    pub view_h: std::cell::Cell<f32>,
}

impl Default for Contours {
    fn default() -> Contours {
        Contours { on: false, auto: true, spacing: DEFAULT, band: false, ranges: RefCell::new(HashMap::new()), view_h: std::cell::Cell::new(900.0) }
    }
}

impl Contours {
    /// The lowest and highest ground of the map (None: no tiles). Only the tiles whose ground
    /// changed are looked at again.
    pub fn range(&self, doc: &Document) -> Option<(f64, f64)> {
        let mut ranges = self.ranges.borrow_mut();
        ranges.retain(|k, _| doc.tiles.contains_key(k));
        for (k, t) in &doc.tiles {
            if ranges.get(k).map(|r| r.0 != t.terrain_rev).unwrap_or(true) {
                let (lo, hi) = t.terrain.heights.iter().filter(|h| h.is_finite()).fold((f32::MAX, f32::MIN), |(lo, hi), h| (lo.min(*h), hi.max(*h)));
                ranges.insert(*k, (t.terrain_rev, lo, hi));
            }
        }
        let (lo, hi) = ranges.values().fold((f32::MAX, f32::MIN), |(lo, hi), r| (lo.min(r.1), hi.max(r.2)));
        (lo <= hi).then_some((lo as f64, hi as f64))
    }

    /// The spacing drawn now (None: off, or the map is flat).
    pub fn spacing_now(&self, doc: &Document, cam: &Camera) -> Option<f64> {
        if !self.on {
            return None;
        }
        let (lo, hi) = self.range(doc)?;
        if is_flat(lo, hi) {
            return None;
        }
        Some(if self.auto {
            let m_per_px = cam.distance * (cam.fov_y as f64 / 2.0).tan() * 2.0 / self.view_h.get().max(100.0) as f64;
            pick_spacing(m_per_px, hi - lo)
        } else {
            clamp_spacing(self.spacing)
        })
    }

    /// What the terrain's shader is given: the spacing (0: no lines), the colour band on, the
    /// lowest and the highest height.
    pub fn uniform(&self, doc: &Document, cam: &Camera) -> [f32; 4] {
        match (self.spacing_now(doc, cam), self.range(doc)) {
            (Some(s), Some((lo, hi))) => [s as f32, if self.band { 1.0 } else { 0.0 }, lo as f32, hi as f32],
            _ => [0.0; 4],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fixed_spacing_stays_in_its_range() {
        assert_eq!(clamp_spacing(0.1), FINEST);
        assert_eq!(clamp_spacing(25.0), COARSEST);
        assert_eq!(clamp_spacing(2.0), 2.0);
        assert_eq!(clamp_spacing(f64::NAN), DEFAULT);
    }

    #[test]
    fn the_automatic_spacing_follows_the_zoom() {
        // (a hilly map of 100 m: a close view gets fine lines, a far one coarse ones)
        let close = pick_spacing(0.05, 100.0);
        let far = pick_spacing(5.0, 100.0);
        assert_eq!(close, FINEST);
        assert!(far > close, "{far}");
        assert!(STEPS.contains(&far));
        // (never coarser than the coarsest step)
        assert_eq!(pick_spacing(1000.0, 500.0), COARSEST);
        // (the zoom only ever makes it coarser)
        let mut last = 0.0;
        for z in [0.01, 0.1, 0.5, 1.0, 2.0, 5.0, 20.0] {
            let s = pick_spacing(z, 200.0);
            assert!(s >= last, "{z}: {s} < {last}");
            last = s;
        }
    }

    #[test]
    fn a_small_range_keeps_fine_lines() {
        // (2 m of height: no spacing coarser than half a metre, so four lines show)
        assert!(pick_spacing(50.0, 2.0) <= 0.5);
        assert_eq!(pick_spacing(50.0, 0.6), FINEST);
        assert!(is_flat(10.0, 10.05));
        assert!(!is_flat(10.0, 10.5));
        assert_eq!(pick_spacing(1.0, 0.0), DEFAULT);
    }

    #[test]
    fn every_fifth_line_is_thick() {
        assert!(is_major(0.0, 1.0));
        assert!(is_major(10.0, 2.0));
        assert!(!is_major(12.0, 2.0));
        assert!(is_major(-5.0, 1.0));
        assert!(is_major(2.5, 0.5));
        assert!(!is_major(2.75, 0.25));
        assert_eq!(label(120.0, 2.0), "120 m");
        assert_eq!(label(2.5, 0.5), "2.5 m");
        assert_eq!(label(3.75, 0.25), "3.75 m");
    }
}
