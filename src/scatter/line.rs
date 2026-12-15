//! Items set out along a line clicked out (a hedge, an avenue, a row of bollards): every
//! `spacing` metres along it, in one row on it or in rows either side, each turned along it.

use glam::DVec2;

use super::Options;
use crate::plants::Rng;
use crate::roads::{heading_of, right};

/// The line moved `d` metres to its right (left when negative): each corner along the mean of
/// its two sides' normals, stretched so the rows keep their distance round a bend (as far as
/// four times it at a sharp one).
pub fn offset(pts: &[DVec2], d: f64) -> Vec<DVec2> {
    if pts.len() < 2 || d == 0.0 {
        return pts.to_vec();
    }
    let side = |a: DVec2, b: DVec2| right(heading_of(b - a));
    (0..pts.len())
        .map(|i| {
            let n = match (i.checked_sub(1).map(|j| pts[j]), pts.get(i + 1)) {
                (Some(a), Some(b)) => {
                    let (n1, n2) = (side(a, pts[i]), side(pts[i], *b));
                    let m = (n1 + n2).normalize_or_zero();
                    if m == DVec2::ZERO { n1 } else { m / m.dot(n1).max(0.25) }
                }
                (None, Some(b)) => side(pts[i], *b),
                (Some(a), None) => side(a, pts[i]),
                (None, None) => DVec2::ZERO,
            };
            pts[i] + n * d
        })
        .collect()
}

/// Every `spacing` metres along a line, from its start: the point and the line's heading.
pub fn along(pts: &[DVec2], spacing: f64) -> Vec<(DVec2, f64)> {
    let mut out = Vec::new();
    if pts.len() < 2 || spacing <= 0.0 {
        return out;
    }
    // (how far into the next segment the next item is)
    let mut next = 0.0;
    for seg in pts.windows(2) {
        let (a, b) = (seg[0], seg[1]);
        let len = (b - a).length();
        if len < 1e-9 {
            continue;
        }
        let h = heading_of(b - a);
        while next <= len + 1e-9 {
            out.push((a.lerp(b, (next / len).min(1.0)), h));
            next += spacing;
        }
        next -= len;
    }
    out
}

/// Where the items of a line go and which way the line runs there: rows as the options say,
/// each item shifted sideways at random. A row on the line's left faces the other way, so
/// objects turned to face the line in one row do so in the other too.
pub fn spots(pts: &[DVec2], spacing: f64, opts: &Options, rng: &mut Rng) -> Vec<(DVec2, f64)> {
    let rows: Vec<f64> = if opts.line_offset <= 0.0 {
        vec![0.0]
    } else if opts.line_both {
        vec![opts.line_offset, -opts.line_offset]
    } else {
        vec![opts.line_offset]
    };
    let mut out = Vec::new();
    for d in rows {
        let row = offset(pts, d);
        for (p, h) in along(&row, spacing) {
            let jitter = (rng.next() * 2.0 - 1.0) * opts.line_jitter.max(0.0);
            let h = if d < 0.0 { (h + 180.0).rem_euclid(360.0) } else { h };
            out.push((p + right(h) * jitter, h));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_go_every_spacing_round_the_corners() {
        let line = vec![DVec2::new(0.0, 0.0), DVec2::new(0.0, 25.0), DVec2::new(15.0, 25.0)];
        let pts = along(&line, 10.0);
        // (40 m of line: at 0, 10, 20, then 5 m round the corner and on: 30, 40)
        assert_eq!(pts.len(), 5);
        assert!((pts[3].0 - DVec2::new(5.0, 25.0)).length() < 1e-9);
        assert!((pts[4].0 - DVec2::new(15.0, 25.0)).length() < 1e-9);
        assert!((pts[0].1 - 0.0).abs() < 1e-9 && (pts[4].1 - 90.0).abs() < 1e-9);
    }

    #[test]
    fn rows_either_side_keep_their_distance() {
        let line = vec![DVec2::new(0.0, 0.0), DVec2::new(0.0, 100.0), DVec2::new(100.0, 100.0)];
        let opts = Options { line_offset: 5.0, line_both: true, ..Default::default() };
        let s = spots(&line, 10.0, &opts, &mut Rng::new(1));
        assert!(s.iter().any(|(p, _)| p.x > 0.0) && s.iter().any(|(p, _)| p.x < 0.0));
        // every item 5 m from the line (round the outside of the corner a little more)
        for (p, _) in &s {
            let d = crate::roads::dist_to_segment(*p, line[0], line[1]).min(crate::roads::dist_to_segment(*p, line[1], line[2]));
            assert!(d > 5.0 - 1e-6 && d < 5.0 * 2f64.sqrt() + 1e-6, "{p:?} {d}");
        }
        // the left row faces back
        let first_left = s.iter().find(|(p, _)| p.x < 0.0).unwrap();
        assert!((first_left.1 - 180.0).abs() < 1e-9);
        // one row only on the right, shifted at random no further than the jitter
        let one = Options { line_offset: 5.0, line_both: false, line_jitter: 1.0, ..Default::default() };
        let s = spots(&line[..2], 10.0, &one, &mut Rng::new(2));
        assert_eq!(s.len(), 11);
        assert!(s.iter().all(|(p, _)| (4.0..=6.0).contains(&p.x)));
        assert!(s.iter().any(|(p, _)| (p.x - 5.0).abs() > 0.05));
    }
}
