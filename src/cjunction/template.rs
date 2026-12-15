//! Junctions of a standard shape for roads that meet as the map data has them: the ways the
//! arms leave set on a few angles a road builder uses (a road going on straight through, side
//! roads square to it or at 45°, 60° … to it, a fork's arms at 15° steps), so a junction is
//! one of a known set of shapes, laid out cleanly, and the roads bend gently onto its arms;
//! kerbs as round as the roads' class wants.

use crate::roads;

/// The steps the arms are set on (degrees): square first, then any 15°.
const SQUARE_WITHIN: f64 = 12.0;
const STEP: f64 = 15.0;
/// No arm is turned further than this to fit a shape (degrees): one that would be keeps its way.
const MOST_TURN: f64 = 25.0;
/// Two arms are the road going on through when they lie this near to straight on (degrees).
const THROUGH_WITHIN: f64 = 20.0;
/// The least gap between neighbouring arms a shape leaves (degrees).
const LEAST_GAP: f64 = 35.0;

/// The pair of arms going on most nearly straight through, within [`THROUGH_WITHIN`], the
/// widest roads first among those near enough alike.
pub fn through_pair(headings: &[f64], widths: &[f64]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize, f64)> = None;
    for i in 0..headings.len() {
        for j in i + 1..headings.len() {
            let off = (180.0 - roads::signed_deg(headings[i] - headings[j]).abs()).abs();
            if off > THROUGH_WITHIN {
                continue;
            }
            // (a wide road's pair beats a narrow one's a little less straight)
            let w = widths.get(i).copied().unwrap_or(0.0).min(widths.get(j).copied().unwrap_or(0.0));
            let score = off - 2.0 * w;
            if best.map(|b| score < b.2).unwrap_or(true) {
                best = Some((i, j, score));
            }
        }
    }
    best.map(|b| (b.0, b.1))
}

/// The arms' headings set on a standard shape: the road going on through made straight, the
/// others square to it or on a 15° step from it (the widest arm's way when none goes through).
/// An arm that would turn more than [`MOST_TURN`], or come nearer a neighbour than
/// [`LEAST_GAP`], keeps its own way.
pub fn regular(headings: &[f64], widths: &[f64]) -> Vec<f64> {
    let n = headings.len();
    let out: Vec<f64> = headings.iter().map(|h| roads::norm_deg(*h)).collect();
    if n < 2 {
        return out;
    }
    match through_pair(headings, widths) {
        Some((i, j)) => {
            let mut out = out;
            // (the middle of the two ways, one turned round)
            let a = roads::norm_deg(out[i] + roads::signed_deg(out[j] + 180.0 - out[i]) / 2.0);
            out[i] = a;
            out[j] = roads::norm_deg(a + 180.0);
            let mut fixed = vec![false; n];
            fixed[i] = true;
            fixed[j] = true;
            snap_round(out, &fixed, a)
        }
        // (no road through: the way of one of the widest arms, the one that turns the others
        // least)
        None => {
            let top = widths.iter().copied().fold(0.0, f64::max);
            let moved = |v: &[f64]| v.iter().zip(&out).map(|(a, b)| roads::signed_deg(a - b).abs()).sum::<f64>();
            (0..n)
                .filter(|w| widths.get(*w).copied().unwrap_or(0.0) >= top - 0.3)
                .map(|w| {
                    let mut fixed = vec![false; n];
                    fixed[w] = true;
                    snap_round(out.clone(), &fixed, out[w])
                })
                .min_by(|a, b| moved(a).total_cmp(&moved(b)))
                .unwrap_or(out.clone())
        }
    }
}

/// The arms not `fixed` set square to `axis` or on a 15° step from it, the nearest to their
/// step first (see [`regular`]).
fn snap_round(mut out: Vec<f64>, fixed: &[bool], axis: f64) -> Vec<f64> {
    let n = out.len();
    let mut rest: Vec<(usize, f64)> = (0..n)
        .filter(|i| !fixed[*i])
        .map(|i| {
            let rel = roads::signed_deg(out[i] - axis);
            let square = (rel / 90.0).round() * 90.0;
            let to = if (rel - square).abs() <= SQUARE_WITHIN { square } else { (rel / STEP).round() * STEP };
            (i, to - rel)
        })
        .collect();
    rest.sort_by(|a, b| a.1.abs().total_cmp(&b.1.abs()));
    for (i, turn) in rest {
        if turn.abs() > MOST_TURN {
            continue;
        }
        let h = roads::norm_deg(out[i] + turn);
        // (never nearer a neighbour than the least gap, or than it already was)
        let clear = (0..n).filter(|k| *k != i).all(|k| roads::signed_deg(out[k] - h).abs() >= LEAST_GAP.min(roads::signed_deg(out[k] - out[i]).abs()));
        if clear {
            out[i] = h;
        }
    }
    out
}

/// Extra layouts for clustered arms. Spread each close pair symmetrically while
/// keeping the cyclic order, including the pair straddling north.
pub fn spread(headings: &[f64], gap: f64) -> Option<Vec<f64>> {
    let n = headings.len();
    if n < 3 || n as f64 * gap > 360.0 {
        return None;
    }
    let mut order: Vec<_> = (0..n).collect();
    order.sort_by(|&a, &b| headings[a].total_cmp(&headings[b]));
    let mut h = headings.to_vec();
    for _ in 0..64 {
        let mut done = true;
        for i in 0..n {
            let (a, b) = (order[i], order[(i + 1) % n]);
            let space = h[b] - h[a] + if i + 1 == n { 360.0 } else { 0.0 };
            if space < gap - 1e-5 {
                h[a] -= (gap - space) * 0.5;
                h[b] += (gap - space) * 0.5;
                done = false;
            }
        }
        if done {
            if h.iter().zip(headings).any(|(a, b)| (a - b).abs() > MOST_TURN) {
                return None;
            }
            return Some(h.into_iter().map(roads::norm_deg).collect());
        }
    }
    None
}

/// The kerb's radius round a corner for roads of these half widths (m): a lane or so for a
/// narrow street, more for wide roads that buses and lorries turn from.
pub fn corner_radius(half_a: f64, half_b: f64) -> f64 {
    let half = half_a.min(half_b);
    if half <= 3.6 {
        6.0
    } else if half <= 5.5 {
        8.0
    } else {
        10.0
    }
}

/// The roundabouts' sizes (the outer kerb's radius, m): a ring is built at the nearest.
pub const RING_SIZES: &[f64] = &[11.0, 13.0, 15.0, 17.5, 20.0, 22.5, 25.0, 30.0, 35.0, 40.0, 45.0, 50.0, 60.0, 70.0, 80.0, 90.0];

/// A roundabout of a standard size for a ring mapped round a middle line of `radius` with
/// `lanes`: its kerb at the nearest of [`RING_SIZES`], its ring as wide as its lanes need (a
/// small one a little wider, for buses), the corners onto it and the islands between the ways
/// in and out as big as its size allows. None when it is bigger than the largest.
pub fn roundabout(radius: f64, lanes: u32) -> Option<super::Ring> {
    let lanes = lanes.clamp(1, 3);
    let width = |r: f64| if lanes == 3 { 13.0 } else if lanes == 2 { 9.5 } else if r <= 13.0 { 7.5 } else if r <= 20.0 { 7.0 } else { 6.5 };
    let outer = radius + width(radius) / 2.0;
    if outer > RING_SIZES[RING_SIZES.len() - 1] + 5.0 {
        return None;
    }
    let r = RING_SIZES.iter().copied().min_by(|a, b| (a - outer).abs().total_cmp(&(b - outer).abs()))?;
    // (two lanes need room for an island in the middle still)
    let r = if lanes >= 2 { r.max(17.5 + 5.0 * (lanes - 2) as f64) } else { r };
    Some(super::Ring { radius: r, width: width(r), lanes, flare: (r * 0.8).clamp(8.0, 15.0), splitter: if r < 15.0 { 2.0 } else if r < 25.0 { 2.5 } else { 3.0 }, ..Default::default() })
}

/// A picture of the installation's `Texture` folder whose name has one of `words`: the
/// plainest such name (no detail map, no night or normal map), None when there is none.
fn texture(omsi: &std::path::Path, words: &[&str]) -> Option<std::path::PathBuf> {
    let dir = std::fs::read_dir(omsi).ok()?.flatten().map(|e| e.path()).find(|p| p.file_name().map(|f| f.to_string_lossy().eq_ignore_ascii_case("texture")).unwrap_or(false))?;
    let mut v: Vec<std::path::PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            let l = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
            p.is_file() && words.iter().any(|w| l.contains(w)) && [".bmp", ".dds", ".jpg", ".png", ".tga"].iter().any(|x| l.ends_with(x)) && !["det", "night", "_nm", "normal", "spec", "mask", "alpha", "feld", "rand", "edge", "kante"].iter().any(|w| l.contains(w))
        })
        .collect();
    v.sort_by_key(|p| (p.file_name().map(|f| f.len()).unwrap_or(0), p.clone()));
    v.into_iter().next()
}

/// A grass picture, for a roundabout's middle island.
pub fn grass(omsi: &std::path::Path) -> Option<std::path::PathBuf> {
    texture(omsi, &["gras", "rasen"])
}

/// A cobbles picture, for the band round a roundabout's island and a mini roundabout's middle.
pub fn cobbles(omsi: &std::path::Path) -> Option<std::path::PathBuf> {
    texture(omsi, &["kopfstein", "pflaster", "cobble"])
}

/// A roundabout dressed as roundabouts of its size are built, `pick` (any number: the place's,
/// say) choosing among the ways that are alike: a small one (up to 11 m) a mini roundabout,
/// its middle and its arms' islands laid on the road to drive over; a compact one (to 20 m) a
/// cobbled band round its grass island for lorries and buses; a bigger one a grass island,
/// now and then cobbled all over instead.
/// `looks` are the grass and cobbles pictures (see [`looks`]).
pub fn dress(ring: &mut super::Ring, looks: &(Option<String>, Option<String>), pick: u64) {
    let (grass, cobbles) = looks.clone();
    ring.flat = ring.radius <= 11.0 && ring.lanes == 1;
    ring.apron = 0.0;
    ring.apron_surface = cobbles.clone();
    ring.island = grass.clone();
    if ring.flat {
        ring.island = cobbles;
        ring.splitter = ring.splitter.min(1.5);
    } else if ring.radius <= 20.0 {
        ring.apron = if ring.radius <= 15.0 { 1.5 } else { 2.0 };
    } else if pick % 5 == 0 {
        ring.island = cobbles.or(grass);
    } else if pick % 5 == 1 {
        ring.apron = 1.5;
    }
}

/// The grass and cobbles pictures of the installation, for [`dress`].
pub fn looks(omsi: &std::path::Path) -> (Option<String>, Option<String>) {
    (grass(omsi).map(|p| p.display().to_string()), cobbles(omsi).map(|p| p.display().to_string()))
}

/// A number for a place, for [`dress`] and the like: the same for the same place.
pub fn pick_at(p: glam::DVec2) -> u64 {
    let (x, y) = ((p.x * 0.5).round() as i64 as u64, (p.y * 0.5).round() as i64 as u64);
    let mut h = x.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ y.wrapping_mul(0xC2B2_AE3D_27D4_EB4F);
    h ^= h >> 31;
    h.wrapping_mul(0x94D0_49BB_1331_11EB) >> 29
}

/// An arm's lanes with a lane more by the middle for turning across the way coming the other
/// way (left where traffic keeps right), `width` wide: the road's own lanes in moved out for
/// it and marked going on (the kerb's one turning too), the lanes out as they are. Empty for
/// a road one way only.
pub fn pocket_lanes(profile: &super::Profile, width: f64, left_hand: bool) -> Vec<super::GateLane> {
    use super::{arrow, GateLane, LaneKind, Way};
    let cars: Vec<&super::Lane> = profile.lanes.iter().filter(|l| l.kind == 0).collect();
    let ins: Vec<&&super::Lane> = cars.iter().filter(|l| l.way == Way::In).collect();
    let outs: Vec<&&super::Lane> = cars.iter().filter(|l| l.way == Way::Out).collect();
    if ins.is_empty() || outs.is_empty() || cars.iter().any(|l| l.way == Way::Both) {
        return Vec::new();
    }
    let mean = |v: &[&&super::Lane]| v.iter().map(|l| l.x).sum::<f64>() / v.len() as f64;
    let side = if mean(&ins) < mean(&outs) { -1.0 } else { 1.0 };
    // (the middle line: between the innermost lanes either way)
    let inner_in = ins.iter().map(|l| l.x * side - l.width / 2.0).fold(f64::INFINITY, f64::min);
    let inner_out = outs.iter().map(|l| -l.x * side - l.width / 2.0).fold(f64::INFINITY, f64::min);
    let mid = side * (inner_in - inner_out) / 2.0;
    let (across, along) = if left_hand { (arrow::RIGHT, arrow::LEFT) } else { (arrow::LEFT, arrow::RIGHT) };
    let mut out = Vec::new();
    let mut id = 1;
    let mut edge = 0.0;
    out.push(GateLane { id, x: mid + side * (edge + width / 2.0), width, way: Way::In, arrows: Some(across), kind: LaneKind::General });
    id += 1;
    edge += width;
    let mut order = ins.clone();
    order.sort_by(|a, b| (a.x * side).total_cmp(&(b.x * side)));
    let last = order.len() - 1;
    for (k, l) in order.into_iter().enumerate() {
        let w = l.width.max(3.0);
        let arrows = if k == last { arrow::STRAIGHT | along } else { arrow::STRAIGHT };
        out.push(GateLane { id, x: mid + side * (edge + w / 2.0), width: w, way: Way::In, arrows: Some(arrows), kind: LaneKind::General });
        id += 1;
        edge += w;
    }
    for l in outs {
        out.push(GateLane { id, x: l.x, width: l.width.max(3.0), way: Way::Out, arrows: None, kind: LaneKind::General });
        id += 1;
    }
    out.sort_by(|a, b| a.x.total_cmp(&b.x));
    out
}

/// What an arm of a standard junction gets beyond the road's own lanes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmKit {
    /// The road's lanes as they are.
    Plain,
    /// A lane more for turning across, by the middle (traffic lights, main roads).
    Pocket,
    /// The ways in and out parted round a refuge island, the crossing through it.
    Refuge,
}

/// An arm of a standard junction made up as `kit` asks; `short` makes its layout as short as
/// it goes (where the road on is short).
pub fn arm_kit(arm: &mut super::Arm, kit: ArmKit, short: bool, left_hand: bool) {
    let (lanes, hold, taper) = match kit {
        ArmKit::Plain => (Vec::new(), None, None),
        ArmKit::Pocket => (pocket_lanes(&arm.profile, 3.0, left_hand), Some(if short { 10.0 } else { 25.0 }), Some(if short { 10.0 } else { 20.0 })),
        ArmKit::Refuge => (split_lanes(&arm.profile, 2.0), Some(if short { 2.0 } else { 6.0 }), Some(if short { 8.0 } else { 14.0 })),
    };
    if lanes.is_empty() {
        (arm.lanes, arm.hold, arm.taper) = (Vec::new(), None, None);
    } else {
        (arm.lanes, arm.hold, arm.taper) = (lanes, hold, taper);
    }
}

/// An arm of a roundabout made ready: its lanes by the ring set apart round an island that
/// runs out a short way and narrows back into the road, a give-way line, the corners onto the
/// ring as round as the ring's.
pub fn ring_arm(arm: &mut super::Arm, ring: &super::Ring) {
    arm.lanes = split_lanes(&arm.profile, ring.splitter);
    arm.stop_line = true;
    arm.corner = ring.flare;
    if !arm.lanes.is_empty() {
        arm.hold = Some(2.0);
        arm.taper = Some((ring.radius * 0.6).clamp(8.0, 16.0));
    }
}

/// An arm's lanes by a roundabout, set apart `gap` m for the island between them: the road's
/// own lanes, the ways in one side of it and the ways out the other. Empty (the road's lanes
/// as they are) for a road one way only.
pub fn split_lanes(profile: &super::Profile, gap: f64) -> Vec<super::GateLane> {
    use super::{GateLane, LaneKind, Way};
    let mut cars: Vec<&super::Lane> = profile.lanes.iter().filter(|l| l.kind == 0).collect();
    cars.sort_by(|a, b| a.x.total_cmp(&b.x));
    let ins: Vec<&&super::Lane> = cars.iter().filter(|l| l.way != Way::Out).collect();
    let outs: Vec<&&super::Lane> = cars.iter().filter(|l| l.way == Way::Out).collect();
    if ins.is_empty() || outs.is_empty() || gap <= 0.0 {
        return Vec::new();
    }
    let mean = |v: &[&&super::Lane]| v.iter().map(|l| l.x).sum::<f64>() / v.len() as f64;
    // (the side the ways in lie: −1 left of the middle, looking out)
    let side_in = if mean(&ins) < mean(&outs) { -1.0 } else { 1.0 };
    let mut out = Vec::new();
    let mut id = 1;
    for (lanes, side, way, least) in [(&ins, side_in, Way::In, 3.5), (&outs, -side_in, Way::Out, 4.0)] {
        // (from the island outwards)
        let mut order: Vec<&&super::Lane> = lanes.to_vec();
        order.sort_by(|a, b| (a.x * side).total_cmp(&(b.x * side)));
        let mut edge = gap / 2.0;
        for l in order {
            let w = l.width.max(least);
            out.push(GateLane { id, x: side * (edge + w / 2.0), width: w, way, arrows: None, kind: LaneKind::General });
            id += 1;
            edge += w;
        }
    }
    out.sort_by(|a, b| a.x.total_cmp(&b.x));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: &[f64], b: &[f64]) -> bool {
        a.len() == b.len() && a.iter().zip(b).all(|(x, y)| roads::signed_deg(x - y).abs() < 1e-6)
    }

    #[test]
    fn a_crooked_crossing_is_made_square_and_its_road_straight() {
        let got = regular(&[3.0, 97.0, 178.0, 265.0], &[4.0, 3.0, 4.0, 3.0]);
        // (the road through: 3° and 178° → 0.5° and 180.5°; the side roads square to it)
        assert!(close(&got, &[0.5, 90.5, 180.5, 270.5]), "{got:?}");
    }

    #[test]
    fn a_side_road_at_a_slant_is_set_on_a_fifteen_degree_step() {
        let got = regular(&[0.0, 52.0, 180.0], &[4.0, 3.0, 4.0]);
        assert!(close(&got, &[0.0, 45.0, 180.0]), "{got:?}");
    }

    #[test]
    fn a_fork_keeps_its_widest_road_and_sets_the_others_on_steps() {
        let got = regular(&[0.0, 128.0, 236.0], &[5.0, 3.0, 3.0]);
        assert!(close(&got, &[0.0, 135.0, 240.0]), "{got:?}");
    }

    #[test]
    fn an_arm_far_from_any_step_or_too_near_a_neighbour_keeps_its_way() {
        // (two side roads 32° apart: snapped they would come nearer still)
        let got = regular(&[0.0, 80.0, 112.0, 180.0], &[4.0, 3.0, 3.0, 4.0]);
        assert!(close(&got, &[0.0, 80.0, 112.0, 180.0]), "{got:?}");
        // (no road through: the widest keeps its way, the others square to it or on a step)
        let got = regular(&[0.0, 100.0, 230.0], &[5.0, 3.0, 3.0]);
        assert!(close(&got, &[0.0, 90.0, 225.0]), "{got:?}");
    }

    #[test]
    fn a_roundabout_takes_the_nearest_size_and_its_arms_part_round_an_island() {
        // (a ring mapped 14 m round its middle, one lane: kerb at 14 + 3.5 = 17.5)
        let r = roundabout(14.0, 1).unwrap();
        assert_eq!(r.radius, 17.5);
        assert!(r.radius - r.width > 8.0);
        assert!(roundabout(120.0, 2).is_none());
        let p = super::super::Profile::default();
        let lanes = split_lanes(&p, 2.5);
        assert_eq!(lanes.len(), 2);
        let (i, o) = (lanes.iter().find(|l| l.way == super::super::Way::In).unwrap(), lanes.iter().find(|l| l.way == super::super::Way::Out).unwrap());
        // (in on the left looking out, as the road has it; 2.5 m apart edge to edge)
        assert!(i.x < 0.0 && o.x > 0.0);
        assert!(((o.x - o.width / 2.0) - (i.x + i.width / 2.0) - 2.5).abs() < 1e-9);
    }

    #[test]
    fn clustered_arms_keep_their_identity_across_north() {
        let h = spread(&[5.0, 90.0, 180.0, 270.0, 355.0], 40.0).unwrap();
        assert!(close(&h, &[20.0, 90.0, 180.0, 270.0, 340.0]));
        assert!(spread(&[0.0, 1.0, 2.0, 180.0], 40.0).is_none());
    }

    #[test]
    fn wide_roads_get_rounder_corners() {
        assert!(corner_radius(3.0, 6.0) < corner_radius(6.0, 6.5));
    }
}
