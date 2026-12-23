//! Stage E — alignment: noisy versions of known geometry, odd frames, fuzz, real OSM ways.
//!
//! `ROADNET_ALIGN_SVG=<dir>` writes a picture of every case there (OSM's line thin red, the
//! fitted chain thick blue, joints as dots, arc centres faint).

use std::fmt::Write as _;
use std::time::Instant;

use openmapper_roadnet::align::{fit, fit_checked, Fit, Problem};
use openmapper_roadnet::geom::{self, dir, hash01, right, turn, Frame, Seg, V2};

// ---------------------------------------------------------------------------------------------
// helpers

fn noise(i: usize, seed: u64, amp: f64) -> f64 {
    (hash01(i as i64, 17, seed) * 2.0 - 1.0) * amp
}

/// A chain (the truth) sampled every `step` m, each point moved sideways by up to `amp`.
fn noisy(truth: &[Seg], step: f64, amp: f64, seed: u64) -> Vec<V2> {
    let total = geom::chain_length(truth);
    let n = (total / step).ceil() as usize;
    (0..=n)
        .map(|i| {
            let f = geom::chain_at(truth, total * i as f64 / n as f64);
            let a = if i == 0 || i == n { 0.0 } else { amp };
            f.at + f.right() * noise(i, seed, a)
        })
        .collect()
}

fn chain(start: V2, heading: f64, parts: &[(f64, f64)]) -> Vec<Seg> {
    // (length, radius) pieces
    let mut out: Vec<Seg> = Vec::new();
    let (mut at, mut h) = (start, heading);
    for &(l, r) in parts {
        let g = Seg { start: at, heading: geom::norm_deg(h), length: l, radius: r };
        at = g.end();
        h = g.end_heading();
        out.push(g);
    }
    out
}

/// Joints closed, ends exact, nothing NaN.
fn assert_valid(segs: &[Seg], line: &[V2], start: Option<Frame>, end: Option<Frame>, what: &str) {
    assert!(!segs.is_empty(), "{what}: empty");
    for g in segs {
        assert!(g.start.is_finite() && g.heading.is_finite() && g.length.is_finite() && g.radius.is_finite() && g.length >= 0.0, "{what}: non-finite {g:?}");
    }
    let (gap, brk) = geom::chain_joints(segs);
    assert!(gap < 1e-3 && brk < 0.01, "{what}: joints gap {gap} break {brk}");
    let (first, last) = (segs[0], segs[segs.len() - 1]);
    match start {
        Some(f) => assert!((first.start - f.at).length() < 1e-3 && turn(first.heading, f.heading).abs() < 0.01, "{what}: off the start frame {:?} vs {f:?}", first.start_frame()),
        None => assert!((first.start - line[0]).length() < 1e-3, "{what}: off the start point"),
    }
    match end {
        Some(f) => assert!((last.end() - f.at).length() < 1e-3 && turn(last.end_heading(), f.heading).abs() < 0.01, "{what}: off the end frame {:?} vs {f:?}", last.end_frame()),
        None => assert!((last.end() - line[line.len() - 1]).length() < 1e-3, "{what}: off the end point"),
    }
}

/// A checked fit: Ok chains valid and sane (no loops the frames forced); Err chains as their
/// problem says.
fn assert_checked(r: &Result<Vec<Seg>, openmapper_roadnet::align::Rejected>, line: &[V2], start: Option<Frame>, end: Option<Frame>, what: &str) {
    let pa = start.map_or(line[0], |f| f.at);
    let pb = end.map_or(line[line.len() - 1], |f| f.at);
    match r {
        Ok(segs) => {
            assert_valid(segs, line, start, end, what);
            let sweep: f64 = segs.iter().map(|g| g.sweep().abs()).sum();
            let net = if start.is_some() && end.is_some() { turn(segs[0].heading, segs[segs.len() - 1].end_heading()).abs() } else { 0.0 };
            let osm_turn: f64 = line.windows(3).map(|w| turn(geom::heading_of(w[1] - w[0]), geom::heading_of(w[2] - w[1])).abs()).sum();
            assert!(sweep <= net + 180.0f64.max(osm_turn + 90.0) + 1e-6, "{what}: loops ({sweep} vs net {net}): {}", describe(segs));
            let len = geom::chain_length(segs);
            assert!(len <= (3.0 * (pb - pa).length() + 20.0).max(2.0 * geom::length(line) + 20.0) + 1e-6, "{what}: too long {len}");
        }
        Err(rj) => {
            let segs = &rj.segs;
            let (gap, brk) = geom::chain_joints(segs);
            assert!(gap < 1e-3 && brk < 0.01, "{what}: joints");
            assert!(segs.iter().all(|g| g.start.is_finite() && g.length.is_finite() && g.radius.is_finite() && g.heading.is_finite()), "{what}: NaN");
            match rj.problem {
                Problem::EndBehindStart => {
                    assert!(segs.len() <= 1 && segs.iter().all(|g| g.radius == 0.0), "{what}: {}", describe(segs));
                }
                Problem::EndHeadingMissed { by } => {
                    let (s, e) = (segs[0], segs[segs.len() - 1]);
                    let (a, b) = (start.unwrap(), end.unwrap());
                    assert!((s.start - a.at).length() < 1e-3 && turn(s.heading, a.heading).abs() < 0.01, "{what}: start");
                    assert!((e.end() - b.at).length() < 1e-3 && turn(e.end_heading(), b.heading + by).abs() < 0.01, "{what}: end");
                    let sweep: f64 = segs.iter().map(|g| g.sweep().abs()).sum();
                    assert!(sweep <= 360.0, "{what}: {}", describe(segs));
                }
                Problem::StartHeadingMissed { by } => {
                    let (s, e) = (segs[0], segs[segs.len() - 1]);
                    let (a, b) = (start.unwrap(), end.unwrap());
                    assert!((e.end() - b.at).length() < 1e-3 && turn(e.end_heading(), b.heading).abs() < 0.01, "{what}: end");
                    assert!((s.start - a.at).length() < 1e-3 && turn(s.heading, a.heading + by).abs() < 0.01, "{what}: start");
                }
            }
        }
    }
}

/// The largest distance from the truth's points to the chain (away from the first/last `skip`
/// metres of the truth).
fn dev_from(segs: &[Seg], truth: &[Seg], skip: f64) -> f64 {
    let total = geom::chain_length(truth);
    let pts = geom::chain_points(segs, 0.25);
    let mut m: f64 = 0.0;
    let mut s = skip;
    while s <= total - skip {
        let p = geom::chain_at(truth, s).at;
        let d = pts.windows(2).map(|w| geom::dist_to_segment(p, w[0], w[1])).fold(f64::INFINITY, f64::min);
        m = m.max(d);
        s += 1.0;
    }
    m
}

/// Arcs turning one way then the other with no straight of a piece's length between them,
/// where either turns less than `small` degrees (a wobble).
fn wobbles(segs: &[Seg], min_piece: f64, small: f64) -> usize {
    let mut n = 0;
    let mut last: Option<f64> = None;
    for g in segs {
        if g.radius != 0.0 {
            let sw = g.sweep();
            if let Some(p) = last {
                if p * sw < 0.0 && (p.abs() < small || sw.abs() < small) {
                    n += 1;
                }
            }
            last = Some(sw);
        } else if g.length >= min_piece {
            last = None;
        }
    }
    n
}

fn short_pieces(segs: &[Seg], min_piece: f64) -> usize {
    segs.iter().filter(|g| g.length < min_piece - 1e-6).count()
}

fn describe(segs: &[Seg]) -> String {
    segs.iter().map(|g| if g.radius == 0.0 { format!("S{:.1}", g.length) } else { format!("A{:.1}r{:.1}", g.length, g.radius) }).collect::<Vec<_>>().join(" ")
}

fn svg(name: &str, line: &[V2], segs: &[Seg], frames: &[Frame]) {
    let Some(dirp) = std::env::var_os("ROADNET_ALIGN_SVG") else { return };
    let mut pts: Vec<V2> = line.to_vec();
    pts.extend(geom::chain_points(segs, 1.0));
    let b = geom::Bbox::of(&pts).grow(10.0);
    let m = (b.max.x - b.min.x).max(b.max.y - b.min.y);
    let b = geom::Bbox { min: b.min, max: b.min + V2::splat(m) };
    let (w, h) = (m, m);
    let sc = 1000.0 / w.max(h);
    let tr = |p: V2| ((p.x - b.min.x) * sc, (b.max.y - p.y) * sc);
    let mut s = String::new();
    let _ = write!(s, r#"<svg xmlns="http://www.w3.org/2000/svg" width="{:.0}" height="{:.0}"><rect width="100%" height="100%" fill="white"/>"#, w * sc, h * sc);
    for g in segs {
        if g.radius != 0.0 {
            let c = g.start + right(g.heading) * g.radius;
            let (x, y) = tr(c);
            let (x0, y0) = tr(g.start);
            let _ = write!(s, r#"<line x1="{x0:.1}" y1="{y0:.1}" x2="{x:.1}" y2="{y:.1}" stroke="lightsteelblue" stroke-width="0.6"/><circle cx="{x:.1}" cy="{y:.1}" r="2" fill="slategray"/>"#);
        }
    }
    let poly = |p: &[V2]| p.iter().map(|q| { let (x, y) = tr(*q); format!("{x:.1},{y:.1}") }).collect::<Vec<_>>().join(" ");
    let _ = write!(s, r#"<polyline points="{}" fill="none" stroke="royalblue" stroke-width="5" stroke-opacity="0.75"/>"#, poly(&geom::chain_points(segs, 0.5)));
    let _ = write!(s, r#"<polyline points="{}" fill="none" stroke="red" stroke-width="1.2"/>"#, poly(line));
    for q in line {
        let (x, y) = tr(*q);
        let _ = write!(s, r#"<circle cx="{x:.1}" cy="{y:.1}" r="1.8" fill="red"/>"#);
    }
    for g in segs {
        let (x, y) = tr(g.start);
        let col = if g.radius == 0.0 { "black" } else { "green" };
        let _ = write!(s, r#"<circle cx="{x:.1}" cy="{y:.1}" r="3.5" fill="{col}"/>"#);
    }
    for f in frames {
        let (x, y) = tr(f.at);
        let (x1, y1) = tr(f.at + f.dir() * (25.0 / sc));
        let _ = write!(s, r#"<line x1="{x:.1}" y1="{y:.1}" x2="{x1:.1}" y2="{y1:.1}" stroke="orange" stroke-width="3"/>"#);
    }
    let _ = write!(s, r#"<text x="8" y="20" font-size="14" font-family="monospace">{name}: {}</text></svg>"#, describe(segs).chars().take(140).collect::<String>());
    let p = std::path::Path::new(&dirp).join(format!("{name}.svg"));
    let _ = std::fs::create_dir_all(&dirp);
    std::fs::write(p, s).unwrap();
}

fn street() -> Fit {
    Fit::for_class(1, 7.0)
}

// ---------------------------------------------------------------------------------------------
// known geometry

#[test]
fn noisy_straight_is_one_straight() {
    let f = street();
    for seed in 0..20 {
        let truth = chain(V2::new(10.0, -40.0), 30.0 + seed as f64 * 7.0, &[(200.0, 0.0)]);
        let line = noisy(&truth, 10.0, 2.0, seed);
        let segs = fit(&line, None, None, f);
        assert_valid(&segs, &line, None, None, "straight");
        if seed == 0 {
            svg("straight", &line, &segs, &[]);
        }
        assert_eq!(segs.len(), 1, "seed {seed}: {}", describe(&segs));
        // with the junctions' frames on the true line
        let (a, b) = (truth[0].start_frame(), truth[0].end_frame());
        let segs = fit(&line, Some(a), Some(b), f);
        assert_valid(&segs, &line, Some(a), Some(b), "straight framed");
        assert_eq!(segs.len(), 1, "framed seed {seed}: {}", describe(&segs));
    }
}

#[test]
fn noisy_l_corner_is_straight_arc_straight() {
    let f = street();
    for (seed, amp, step) in [(1, 0.0, 5.0), (2, 0.5, 5.0), (3, 1.0, 4.0), (4, 1.5, 6.0), (5, 1.0, 8.0), (6, 0.7, 3.0)] {
        let truth = chain(V2::ZERO, 10.0 * seed as f64, &[(100.0, 0.0), (20.0 * std::f64::consts::FRAC_PI_2, 20.0), (100.0, 0.0)]);
        let line = noisy(&truth, step, amp, seed);
        let segs = fit(&line, None, None, f);
        svg(&format!("lcorner{seed}"), &line, &segs, &[]);
        assert_valid(&segs, &line, None, None, "L");
        let arcs: Vec<&Seg> = segs.iter().filter(|g| g.radius != 0.0).collect();
        assert!(segs.len() <= 3 && arcs.len() == 1, "seed {seed}: {}", describe(&segs));
        assert!((arcs[0].radius - 20.0).abs() <= 5.0, "seed {seed}: {}", describe(&segs));
        assert_eq!(short_pieces(&segs, f.min_piece), 0, "seed {seed}: {}", describe(&segs));
        let d = dev_from(&segs, &truth, 0.0);
        assert!(d < f.tolerance + amp, "seed {seed}: deviation {d}");
        // the same between frames on the true ends
        let (a, b) = (truth[0].start_frame(), truth[2].end_frame());
        let segs = fit(&line, Some(a), Some(b), f);
        svg(&format!("lcorner{seed}_framed"), &line, &segs, &[a, b]);
        assert_valid(&segs, &line, Some(a), Some(b), "L framed");
        assert!(segs.len() <= 3, "framed seed {seed}: {}", describe(&segs));
    }
}

#[test]
fn sharp_corner_gets_a_kerb_curve() {
    // OSM draws a corner where the road has a curve: one node
    let f = street();
    let line = vec![V2::ZERO, V2::new(0.0, 60.0), V2::new(80.0, 60.0)];
    let segs = fit(&line, None, None, f);
    svg("sharp_corner", &line, &segs, &[]);
    assert_valid(&segs, &line, None, None, "corner");
    assert_eq!(segs.len(), 3, "{}", describe(&segs));
    assert!(segs[1].radius >= f.min_radius && segs[1].radius < 40.0, "{}", describe(&segs));
}

#[test]
fn s_bend() {
    let f = street();
    for seed in 0..6 {
        let truth = chain(V2::ZERO, 0.0, &[(80.0, 0.0), (60.0 * 0.8, 60.0), (30.0, 0.0), (60.0 * 0.8, -60.0), (80.0, 0.0)]);
        let line = noisy(&truth, 6.0, 0.8, seed);
        let segs = fit(&line, None, None, f);
        svg(&format!("s_bend{seed}"), &line, &segs, &[]);
        assert_valid(&segs, &line, None, None, "S");
        assert!(segs.len() <= 6, "{}", describe(&segs));
        assert_eq!(wobbles(&segs, f.min_piece, 15.0), 0, "{}", describe(&segs));
        assert_eq!(short_pieces(&segs, f.min_piece), 0, "{}", describe(&segs));
        let d = dev_from(&segs, &truth, 0.0);
        assert!(d < 2.5, "deviation {d}: {}", describe(&segs));
    }
}

#[test]
fn quarter_circle_of_six_nodes() {
    let f = street();
    let r = 40.0;
    let line: Vec<V2> = (0..6).map(|k| {
        let a = (k as f64 / 5.0) * std::f64::consts::FRAC_PI_2;
        V2::new(r - r * a.cos(), r * a.sin())
    }).collect();
    let segs = fit(&line, None, None, f);
    svg("quarter", &line, &segs, &[]);
    assert_valid(&segs, &line, None, None, "quarter");
    let arcs: Vec<&Seg> = segs.iter().filter(|g| g.radius != 0.0).collect();
    assert!(arcs.len() == 1 && segs.len() <= 3, "{}", describe(&segs));
    assert!((arcs[0].radius - r).abs() < 8.0, "{}", describe(&segs));
    // with the circle's own tangents as frames: one arc
    let (a, b) = (Frame::new(line[0], 0.0), Frame::new(line[5], 90.0));
    let segs = fit(&line, Some(a), Some(b), f);
    svg("quarter_framed", &line, &segs, &[a, b]);
    assert_valid(&segs, &line, Some(a), Some(b), "quarter framed");
    assert_eq!(segs.len(), 1, "{}", describe(&segs));
    assert!((segs[0].radius - r).abs() < 1e-6);
}

#[test]
fn roundabout_arm_approach() {
    // a street curving gently onto a roundabout: its arm (radial) is a little off OSM's line
    let f = street();
    for (k, (off, rot)) in [(0.0, 0.0), (1.5, 4.0), (-2.0, -6.0), (3.0, 10.0)].into_iter().enumerate() {
        let truth = chain(V2::new(-150.0, 30.0), 100.0, &[(60.0, 0.0), (300.0 * 0.12, -300.0), (90.0, 0.0)]);
        let line = noisy(&truth, 8.0, 0.6, k as u64);
        let e = truth[2].end_frame();
        let end = Frame::new(e.at + e.right() * off, e.heading + rot);
        let mut l2 = line.clone();
        *l2.last_mut().unwrap() = end.at;
        let segs = fit(&l2, None, Some(end), f);
        svg(&format!("roundabout_arm{k}"), &l2, &segs, &[end]);
        assert_valid(&segs, &l2, None, Some(end), "arm");
        assert_eq!(wobbles(&segs, f.min_piece, 8.0), 0, "{}", describe(&segs));
        assert!(segs.iter().all(|g| g.radius == 0.0 || g.radius.abs() >= f.min_radius), "{}", describe(&segs));
        assert!(segs.len() <= 6, "{}", describe(&segs));
        assert!(dev_from(&segs, &truth, 25.0) < f.tolerance + 1.0 + off.abs() * 0.3, "{}", describe(&segs));
    }
}

#[test]
fn short_offset_street_is_an_s() {
    let f = street();
    for (len, off) in [(2.0, 0.3), (4.0, 0.6), (6.0, 1.0), (5.0, 0.0), (3.0, -0.5)] {
        let a = Frame::new(V2::new(5.0, 5.0), 75.0);
        let b = Frame::new(a.local(len, off), 75.0 + 1.0);
        let line = vec![a.at, b.at];
        let segs = fit(&line, Some(a), Some(b), f);
        svg(&format!("short_{len}_{off}"), &line, &segs, &[a, b]);
        assert_valid(&segs, &line, Some(a), Some(b), "short");
        assert!(segs.len() <= 3, "{}", describe(&segs));
        let turned: f64 = segs.iter().map(|g| g.sweep().abs()).sum();
        assert!(turned < 60.0, "{}", describe(&segs));
    }
}

#[test]
fn collinear_frames_give_one_straight() {
    let f = street();
    let a = Frame::new(V2::new(0.0, 0.0), 45.0);
    let b = Frame::new(a.local(120.0, 0.0), 45.0);
    let truth = vec![Seg::straight(a.at, 45.0, 120.0)];
    let mut line = noisy(&truth, 15.0, 1.0, 9);
    line[0] = a.at;
    *line.last_mut().unwrap() = b.at;
    let segs = fit(&line, Some(a), Some(b), f);
    assert_valid(&segs, &line, Some(a), Some(b), "collinear");
    assert_eq!(segs.len(), 1, "{}", describe(&segs));
}

#[test]
fn backwards_frames_never_fail() {
    let f = street();
    let line = vec![V2::ZERO, V2::new(0.0, 30.0), V2::new(5.0, 60.0)];
    for (ha, hb) in [(180.0, 0.0), (0.0, 180.0), (180.0, 180.0), (90.0, 270.0), (135.0, -135.0), (0.0, 0.0)] {
        let a = Frame::new(line[0], ha);
        let b = Frame::new(line[2], hb);
        let r = fit_checked(&line, Some(a), Some(b), f);
        let segs = fit(&line, Some(a), Some(b), f);
        svg(&format!("backwards_{ha}_{hb}"), &line, &segs, &[a, b]);
        assert_checked(&r, &line, Some(a), Some(b), &format!("backwards {ha} {hb}"));
    }
    // both frames on one point
    let a = Frame::new(V2::ZERO, 0.0);
    let r = fit_checked(&[V2::ZERO, V2::ZERO], Some(a), Some(Frame::new(V2::ZERO, 90.0)), f);
    assert!(matches!(r, Err(ref e) if e.problem == Problem::EndBehindStart && e.segs.is_empty()), "{r:?}");
}

#[test]
fn bad_frames_fail_safe() {
    let f = street();
    // the end frame behind the start frame along the street (both facing along it)
    let line = vec![V2::ZERO, V2::new(0.0, 40.0)];
    let a = Frame::new(V2::new(0.0, 25.0), 0.0);
    let b = Frame::new(V2::new(0.0, 15.0), 0.0);
    let r = fit_checked(&[a.at, b.at], Some(a), Some(b), f);
    assert_checked(&r, &line, Some(a), Some(b), "behind");
    assert!(matches!(r, Err(ref e) if e.problem == Problem::EndBehindStart), "{r:?}");
    assert_eq!(fit(&[a.at, b.at], Some(a), Some(b), f).len(), 1);
    // a free end behind the start frame (a dead end shorter than the junction's reach)
    let r = fit_checked(&[a.at, V2::new(0.5, 20.0)], Some(a), None, f);
    assert!(matches!(r, Err(ref e) if e.problem == Problem::EndBehindStart), "{r:?}");
    let r = fit_checked(&[V2::new(0.5, 30.0), b.at], None, Some(b), f);
    assert!(matches!(r, Err(ref e) if e.problem == Problem::EndBehindStart), "{r:?}");
    // the end frame facing against the street: start exact, end point exact, heading missed
    let a = Frame::new(V2::ZERO, 0.0);
    let b = Frame::new(V2::new(1.0, 12.0), 180.0);
    let r = fit_checked(&[a.at, b.at], Some(a), Some(b), f);
    assert_checked(&r, &[a.at, b.at], Some(a), Some(b), "end against");
    assert!(matches!(r, Err(ref e) if matches!(e.problem, Problem::EndHeadingMissed { .. })), "{r:?}");
    // the start frame facing against it
    let a = Frame::new(V2::ZERO, 180.0);
    let b = Frame::new(V2::new(-1.0, 12.0), 0.0);
    let r = fit_checked(&[a.at, b.at], Some(a), Some(b), f);
    assert_checked(&r, &[a.at, b.at], Some(a), Some(b), "start against");
    assert!(matches!(r, Err(ref e) if matches!(e.problem, Problem::StartHeadingMissed { .. })), "{r:?}");
    // close frames side by side, both facing along: no loop
    let a = Frame::new(V2::ZERO, 90.0);
    let b = Frame::new(V2::new(2.0, 12.0), 90.0);
    let r = fit_checked(&[a.at, b.at], Some(a), Some(b), f);
    assert_checked(&r, &[a.at, b.at], Some(a), Some(b), "side by side");
    let segs = fit(&[a.at, b.at], Some(a), Some(b), f);
    svg("side_by_side", &[a.at, b.at], &segs, &[a, b]);
    let sweep: f64 = segs.iter().map(|g| g.sweep().abs()).sum();
    assert!(sweep <= 180.0 + 1e-6, "{}", describe(&segs));
}

#[test]
fn two_points_and_degenerate_lines() {
    let f = street();
    let line = vec![V2::new(1.0, 2.0), V2::new(40.0, 70.0)];
    let segs = fit(&line, None, None, f);
    assert_valid(&segs, &line, None, None, "two points");
    assert_eq!(segs.len(), 1);
    assert!(fit(&[], None, None, f).is_empty());
    assert!(fit(&[V2::ONE], None, None, f).is_empty());
    let line = vec![V2::ZERO, V2::new(f64::NAN, 1.0), V2::new(0.0, 50.0), V2::new(0.0, 50.0)];
    let segs = fit(&line, None, None, f);
    assert_valid(&segs, &[V2::ZERO, V2::new(0.0, 50.0)], None, None, "nan");
    // one frame, a free end, nothing between
    let a = Frame::new(V2::ZERO, 20.0);
    let line = vec![V2::ZERO, V2::new(10.0, 30.0)];
    let segs = fit(&line, Some(a), None, f);
    assert_valid(&segs, &line, Some(a), None, "frame to point");
}

#[test]
fn closed_loop() {
    let f = street();
    let r = 50.0;
    let line: Vec<V2> = (0..=24).map(|k| {
        let a = k as f64 / 24.0 * std::f64::consts::TAU;
        V2::new(r * a.cos(), r * a.sin()) + V2::new(noise(k, 3, 0.5), noise(k, 4, 0.5))
    }).collect();
    let mut line = line;
    let first = line[0];
    *line.last_mut().unwrap() = first;
    let segs = fit(&line, None, None, f);
    svg("loop", &line, &segs, &[]);
    assert_valid(&segs, &line, None, None, "loop");
    assert_eq!(wobbles(&segs, f.min_piece, 10.0), 0, "{}", describe(&segs));
    let pts = geom::chain_points(&segs, 1.0);
    for p in &line {
        let d = pts.windows(2).map(|w| geom::dist_to_segment(*p, w[0], w[1])).fold(f64::INFINITY, f64::min);
        assert!(d < 4.0, "{d}: {}", describe(&segs));
    }
}

#[test]
fn long_line_is_fast() {
    let f = Fit::for_class(0, 10.0);
    // 1 km, 200 nodes: straights and bends of several radii, with noise
    let truth = chain(V2::ZERO, 0.0, &[(150.0, 0.0), (120.0, 200.0), (100.0, 0.0), (90.0, -150.0), (200.0, 0.0), (140.0, 400.0), (200.0, 0.0)]);
    let line = noisy(&truth, 5.0, 1.0, 5);
    let segs = fit(&line, None, None, f);
    svg("long", &line, &segs, &[]);
    assert_valid(&segs, &line, None, None, "long");
    let a = truth[0].start_frame();
    let b = truth[truth.len() - 1].end_frame();
    let t = Instant::now();
    let n = 20;
    for _ in 0..n {
        std::hint::black_box(fit(&line, None, None, f));
    }
    eprintln!("long line free: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / n as f64);
    let t = Instant::now();
    for _ in 0..n {
        std::hint::black_box(fit(&line, Some(a), Some(b), f));
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
    let segs = fit(&line, Some(a), Some(b), f);
    eprintln!("long line: {} nodes -> {} pieces in {ms:.2} ms: {}", line.len(), segs.len(), describe(&segs));
    assert_valid(&segs, &line, Some(a), Some(b), "long framed");
    assert!(dev_from(&segs, &truth, 0.0) < 3.0);
    assert!(segs.len() <= 14, "{}", describe(&segs));
    assert!(ms < 10.0, "{ms} ms");
}

// ---------------------------------------------------------------------------------------------
// fuzz

#[test]
fn fuzz_never_fails() {
    let mut worst = 0.0f64;
    let t = Instant::now();
    let n = 3000;
    let mut ok = 0;
    let mut rejected = std::collections::BTreeMap::new();
    for i in 0..n {
        let u = |k: i64| hash01(i, k, 77);
        let np = 2 + (u(1) * 12.0) as usize;
        let scale = [3.0, 10.0, 60.0, 300.0][(u(2) * 4.0) as usize];
        let mut line = Vec::new();
        let mut p = V2::new(u(3) * 100.0, u(4) * 100.0);
        let mut h = u(5) * 360.0;
        for k in 0..np {
            line.push(p);
            h += (u(10 + k as i64) - 0.5) * [10.0, 60.0, 200.0][(u(6) * 3.0) as usize];
            p += dir(h) * scale * (0.2 + u(30 + k as i64));
        }
        let class = (u(7) * 4.0) as u8;
        let f = Fit::for_class(class, 3.0 + u(8) * 12.0);
        let jitter = |k: i64| (u(k) - 0.5) * [2.0, 20.0, 90.0, 360.0][(u(k + 1) * 4.0) as usize];
        let start = (u(50) < 0.7).then(|| Frame::new(line[0] + V2::new(u(51) - 0.5, u(52) - 0.5) * 2.0, geom::heading_of(line[1] - line[0]) + jitter(53)));
        let end = (u(60) < 0.7).then(|| {
            let n = line.len();
            Frame::new(line[n - 1] + V2::new(u(61) - 0.5, u(62) - 0.5) * 2.0, geom::heading_of(line[n - 1] - line[n - 2]) + jitter(63))
        });
        let mut l2 = line.clone();
        if let Some(f) = start {
            l2[0] = f.at;
        }
        if let Some(f) = end {
            let n = l2.len();
            l2[n - 1] = f.at;
        }
        let t0 = Instant::now();
        let r = fit_checked(&l2, start, end, f);
        worst = worst.max(t0.elapsed().as_secs_f64() * 1000.0);
        if (l2[0] - l2[l2.len() - 1]).length() < 1e-3 && (start.is_none() || end.is_none()) {
            continue;
        }
        match &r {
            Ok(_) => ok += 1,
            Err(e) => *rejected.entry(format!("{:?}", e.problem).split(' ').next().unwrap().to_string()).or_insert(0) += 1,
        }
        let what = format!("fuzz {i}: {l2:?} {start:?} {end:?} {f:?}");
        assert_checked(&r, &l2, start, end, &what);
    }
    eprintln!("fuzz: {n} in {:.1} ms, worst {worst:.2} ms; ok {ok}, rejected {rejected:?}", t.elapsed().as_secs_f64() * 1000.0);
}

// ---------------------------------------------------------------------------------------------
// real OSM ways (free ends; the extracts are optional)

#[test]
fn real_ways() {
    for name in openmapper_roadnet::fixture::names() {
        let Some(input) = openmapper_roadnet::fixture::load(&name, 450.0) else { continue };
        let (mut n, mut pieces, mut nodes, mut worst_dev, mut short, mut wob, mut sharp) = (0, 0, 0, 0.0f64, 0, 0, 0);
        let mut devs: Vec<f64> = Vec::new();
        let t = Instant::now();
        let mut worst_t = 0.0f64;
        let mut worst_case = String::new();
        let mut pics = 0;
        let mut fpics = 0;
        let (mut framed, mut framed_pieces, mut fwob, mut framed_rejected) = (0, 0, 0, 0);
        for w in &input.ways {
            let hw = w.tag("highway");
            if hw.is_empty() || w.pts.len() < 2 {
                continue;
            }
            let class = match hw {
                "motorway" | "trunk" | "primary" | "secondary" | "motorway_link" | "trunk_link" | "primary_link" | "secondary_link" => 0,
                "tertiary" | "unclassified" | "residential" | "living_street" | "tertiary_link" => 1,
                "service" | "track" => 2,
                _ => continue,
            };
            let pts: Vec<V2> = w.pts.clone();
            if geom::length(&pts) < 1.0 {
                continue;
            }
            let f = Fit::for_class(class, [10.0, 7.0, 5.0][class as usize]);
            let t0 = Instant::now();
            let r = fit_checked(&pts, None, None, f);
            assert!(r.is_ok(), "{name} way {}: free ends rejected", w.id);
            let segs = r.unwrap();
            worst_t = worst_t.max(t0.elapsed().as_secs_f64() * 1000.0);
            if (pts[0] - pts[pts.len() - 1]).length() < 1e-3 && segs.is_empty() {
                continue;
            }
            assert_valid(&segs, &pts, None, None, &format!("{name} way {}", w.id));
            let cp = geom::chain_points(&segs, 0.5);
            let dev = pts.iter().map(|p| cp.windows(2).map(|q| geom::dist_to_segment(*p, q[0], q[1])).fold(f64::INFINITY, f64::min)).fold(0.0, f64::max);
            devs.push(dev);
            if dev > worst_dev {
                worst_dev = dev;
                worst_case = format!("way {} ({hw}, {} nodes): {}", w.id, pts.len(), describe(&segs));
            }
            if dev > 6.0 && pics < 6 {
                pics += 1;
                svg(&format!("real_{name}_{}", w.id), &pts, &segs, &[]);
            }
            // the same between frames near its ends (as junction arms give them: the street's
            // heading over its first metres, a little off)
            if geom::length(&pts) > 8.0 {
                let k = w.id;
                let ha = geom::end_heading(&pts, false, 12.0) + 180.0 + (hash01(k, 1, 3) - 0.5) * 6.0;
                let hb = geom::end_heading(&pts, true, 12.0) + (hash01(k, 2, 3) - 0.5) * 6.0;
                let a = Frame::new(pts[0] + dir(ha + 90.0) * (hash01(k, 3, 3) - 0.5), ha);
                let b = Frame::new(pts[pts.len() - 1] + dir(hb + 90.0) * (hash01(k, 4, 3) - 0.5), hb);
                let mut l2 = pts.clone();
                l2[0] = a.at;
                let m = l2.len();
                l2[m - 1] = b.at;
                let t0 = Instant::now();
                let r = fit_checked(&l2, Some(a), Some(b), f);
                worst_t = worst_t.max(t0.elapsed().as_secs_f64() * 1000.0);
                assert_checked(&r, &l2, Some(a), Some(b), &format!("{name} way {} framed", w.id));
                if r.is_err() {
                    framed_rejected += 1;
                }
                let fs = match r {
                    Ok(s) => s,
                    Err(e) => e.segs,
                };
                framed_pieces += fs.len();
                if wobbles(&fs, f.min_piece, 5.0) > 0 && fpics < 4 {
                    fpics += 1;
                    svg(&format!("framed_{name}_{}", w.id), &l2, &fs, &[a, b]);
                }
                framed += 1;
                fwob += wobbles(&fs, f.min_piece, 5.0);
            }
            n += 1;
            nodes += pts.len();
            pieces += segs.len();
            short += short_pieces(&segs, f.min_piece).min(segs.len().saturating_sub(1));
            wob += wobbles(&segs, f.min_piece, 5.0);
            sharp += segs.iter().filter(|g| g.radius != 0.0 && g.radius.abs() < f.min_radius - 1e-6).count();
        }
        devs.sort_by(f64::total_cmp);
        let q = |f: f64| devs.get(((devs.len() as f64 - 1.0) * f) as usize).copied().unwrap_or(0.0);
        eprintln!(
            "{name}: {n} ways, {nodes} nodes -> {pieces} pieces; dev median {:.2} p90 {:.2} p99 {:.2} max {worst_dev:.2} [{worst_case}]; short {short}, wobbles {wob}, too sharp {sharp}; framed: {framed} ways -> {framed_pieces} pieces ({framed_rejected} rejected), {fwob} gentle S between conflicting frames; {:.1} ms total, worst {worst_t:.2} ms",
            q(0.5),
            q(0.9),
            q(0.99),
            t.elapsed().as_secs_f64() * 1000.0
        );
    }
}
