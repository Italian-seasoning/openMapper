//! Street furniture and street trees: what a street has besides its roadway. Street lamps
//! along every street at its kerb (OSM's own `highway=street_lamp` where a street has them),
//! trees along residential streets in the verge behind the sidewalk, and the benches, bins,
//! hydrants, bollards and post boxes OSM has as points, each turned to the street it stands by.
//! Nothing is put on a road, a building or water.

use std::collections::HashMap;

use glam::DVec2;

use super::buildings::{chance, inside};
use super::catalogue::Catalogue;
use super::green::{Keep, TreePlan};
use super::roads::RoadPlan;
use super::{Evidence, Options};
use crate::roads::{dist_to_segment, heading_of};

/// A kind of street furniture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Prop {
    Lamp,
    Bench,
    Bin,
    Hydrant,
    Bollard,
    PostBox,
    BikeRack,
}

impl Prop {
    pub const ALL: [Prop; 7] = [Prop::Lamp, Prop::Bench, Prop::Bin, Prop::Hydrant, Prop::Bollard, Prop::PostBox, Prop::BikeRack];

    /// Words in an object's file or folder name that make it one of these.
    pub fn words(self) -> &'static [&'static str] {
        match self {
            Prop::Lamp => &["laterne", "strassenlampe", "straßenlampe", "streetlamp", "street_lamp", "streetlight", "street_light", "lamppost", "lamp_post", "leuchte", "фонар"],
            Prop::Bench => &["bench", "sitzbank", "parkbank", "скамей", "лавк"],
            Prop::Bin => &["muelleimer", "mülleimer", "papierkorb", "abfallkorb", "abfalleimer", "trashcan", "trash_can", "wastebin", "waste_bin", "litter", "урн"],
            Prop::Hydrant => &["hydrant", "гидрант"],
            Prop::Bollard => &["poller", "bollard", "столбик"],
            Prop::PostBox => &["briefkasten", "postbox", "post_box", "mailbox", "почтов"],
            Prop::BikeRack => &["fahrradstaender", "fahrradständer", "bikerack", "bike_rack", "bicycle_parking", "велопарк"],
        }
    }

    /// Whether a model of this size (width, depth, height: m) can be one of these.
    pub fn fits(self, (w, d, h): (f64, f64, f64)) -> bool {
        let foot = w.max(d);
        match self {
            Prop::Lamp => (3.0..16.0).contains(&h) && foot < 4.0,
            Prop::Bench => h < 1.6 && foot < 4.0 && foot > 0.8,
            Prop::Bin => h < 1.6 && foot < 1.2,
            Prop::Hydrant => h < 1.6 && foot < 1.0,
            Prop::Bollard => h < 1.6 && foot < 0.8,
            Prop::PostBox => h < 2.2 && foot < 1.5,
            Prop::BikeRack => h < 1.6 && foot < 8.0,
        }
    }

    /// The kind an OSM point is.
    pub fn of_osm(tag: &dyn Fn(&str) -> String) -> Option<Prop> {
        Some(match (tag("highway").as_str(), tag("amenity").as_str(), tag("emergency").as_str(), tag("barrier").as_str(), tag("leisure").as_str()) {
            ("street_lamp", ..) => Prop::Lamp,
            (_, "bench", ..) | (.., "picnic_table") => Prop::Bench,
            (_, "waste_basket", ..) => Prop::Bin,
            (_, _, "fire_hydrant", ..) => Prop::Hydrant,
            (_, _, _, "bollard", _) => Prop::Bollard,
            (_, "post_box", ..) => Prop::PostBox,
            (_, "bicycle_parking", ..) => Prop::BikeRack,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        use crate::i18n::tr;
        match self {
            Prop::Lamp => tr("street lamps", "фонарей"),
            Prop::Bench => tr("benches", "скамеек"),
            Prop::Bin => tr("bins", "урн"),
            Prop::Hydrant => tr("hydrants", "гидрантов"),
            Prop::Bollard => tr("bollards", "столбиков"),
            Prop::PostBox => tr("post boxes", "почтовых ящиков"),
            Prop::BikeRack => tr("bicycle stands", "велопарковок"),
        }
    }
}

/// A piece of street furniture to put: where, turned which way (an object's -y, the side a
/// lamp's arm and a bench's seat are on, towards the street) and what.
#[derive(Clone, Debug)]
pub struct PropPlan {
    pub at: DVec2,
    pub heading: f64,
    pub kind: Prop,
}

/// Street lamps a street of this class has (spacing along it, m); None: no lamps.
fn lamp_spacing(class: u8, link: bool) -> Option<f64> {
    match (class, link) {
        (0, _) => Some(32.0),
        (1, _) => Some(36.0),
        _ => None,
    }
}

/// Blocked places by 25 m cells: roadways (the carriageways alone), road corridors (with their
/// sidewalks), buildings and water.
struct Blocked<'a> {
    road: HashMap<(i64, i64), Vec<(DVec2, DVec2, f64)>>,
    walk: HashMap<(i64, i64), Vec<(DVec2, DVec2, f64)>>,
    polys: HashMap<(i64, i64), Vec<usize>>,
    all: Vec<&'a Vec<DVec2>>,
}

const CELL: f64 = 25.0;

fn cell(p: DVec2) -> (i64, i64) {
    ((p.x / CELL).floor() as i64, (p.y / CELL).floor() as i64)
}

fn index_lines(lines: &[(Vec<DVec2>, f64)], reach: f64) -> HashMap<(i64, i64), Vec<(DVec2, DVec2, f64)>> {
    let mut out: HashMap<(i64, i64), Vec<(DVec2, DVec2, f64)>> = HashMap::new();
    for (axis, half) in lines {
        for w in axis.windows(2) {
            let r = DVec2::splat(half + reach);
            let (a, c) = (cell(w[0].min(w[1]) - r), cell(w[0].max(w[1]) + r));
            for x in a.0..=c.0 {
                for y in a.1..=c.1 {
                    out.entry((x, y)).or_default().push((w[0], w[1], *half));
                }
            }
        }
    }
    out
}

impl<'a> Blocked<'a> {
    fn new(keep: &'a Keep, roadways: &[(Vec<DVec2>, f64)]) -> Blocked<'a> {
        let mut b = Blocked { road: index_lines(roadways, 2.0), walk: index_lines(keep.corridors, 2.0), polys: HashMap::new(), all: keep.buildings.iter().chain(keep.water.iter()).collect() };
        for (i, p) in b.all.iter().enumerate() {
            let (lo, hi) = p.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, c), q| (a.min(*q), c.max(*q)));
            let (a, c) = (cell(lo - DVec2::splat(4.0)), cell(hi + DVec2::splat(4.0)));
            for x in a.0..=c.0 {
                for y in a.1..=c.1 {
                    b.polys.entry((x, y)).or_default().push(i);
                }
            }
        }
        b
    }

    fn clear_of(map: &HashMap<(i64, i64), Vec<(DVec2, DVec2, f64)>>, p: DVec2, gap: f64) -> bool {
        !map.get(&cell(p)).into_iter().flatten().any(|(a, b, r)| dist_to_segment(p, *a, *b) < r + gap)
    }

    /// Whether `p` is `road` m clear of every carriageway, `walk` m clear of every corridor
    /// (none: corridors not looked at) and `clear` m clear of buildings and water.
    fn free(&self, p: DVec2, road: f64, walk: Option<f64>, clear: f64) -> bool {
        if !Self::clear_of(&self.road, p, road) || walk.is_some_and(|g| !Self::clear_of(&self.walk, p, g)) {
            return false;
        }
        !self.polys.get(&cell(p)).into_iter().flatten().any(|i| {
            let poly = self.all[*i];
            inside(poly, p) || (clear > 0.0 && (0..poly.len()).any(|k| dist_to_segment(p, poly[k], poly[(k + 1) % poly.len()]) < clear))
        })
    }
}

/// The street the point is beside (within `reach` m of its corridor): its index, the nearest
/// point on its axis and the heading from there to the point.
fn street_beside(roads: &RoadPlan, p: DVec2, reach: f64) -> Option<(usize, DVec2, f64)> {
    let mut best: Option<(f64, usize, DVec2)> = None;
    for (i, s) in roads.net.streets.iter().enumerate() {
        let lim = roads.net.corridor(i) + reach;
        for w in s.axis.windows(2) {
            let d = w[1] - w[0];
            let t = ((p - w[0]).dot(d) / d.length_squared().max(1e-12)).clamp(0.0, 1.0);
            let q = w[0] + d * t;
            let dist = (p - q).length();
            if dist < lim && best.map_or(true, |b| dist < b.0) {
                best = Some((dist, i, q));
            }
        }
    }
    best.map(|(_, i, q)| (i, q, heading_of(p - q)))
}

/// How far from a node of the network (a junction: three or more streets) a street's lamps and
/// trees keep: past its corner.
fn junction_clear(roads: &RoadPlan, node: usize) -> f64 {
    let net = &roads.net;
    if net.degree(node) < 3 {
        return 0.0;
    }
    let widest = net.streets.iter().enumerate().filter(|(_, s)| s.ends.contains(&node)).map(|(i, _)| net.corridor(i)).fold(0.0, f64::max);
    widest + 6.0
}

/// What goes along the streets and what OSM has as points. (props, street trees)
pub fn plan(ev: &Evidence, opt: &Options, cat: &Catalogue, roads: Option<&RoadPlan>, keep: &Keep) -> (Vec<PropPlan>, Vec<TreePlan>) {
    let mut props: Vec<PropPlan> = Vec::new();
    let mut trees: Vec<TreePlan> = Vec::new();
    let roadways: Vec<(Vec<DVec2>, f64)> = roads.map(|r| r.net.streets.iter().map(|s| (s.axis.clone(), s.width * 0.5 + s.median * 0.5)).chain(r.tracks.iter().map(|t| (t.0.clone(), 2.0))).collect()).unwrap_or_default();
    let blocked = Blocked::new(keep, &roadways);
    // OSM's points: each turned to the street it stands by (its seat, its arm towards it)
    let mut osm_lamps: Vec<DVec2> = Vec::new();
    if opt.furniture || opt.lamps {
        for p in &ev.osm.points {
            let tag = |k: &str| p.tag(k).to_string();
            let Some(kind) = Prop::of_osm(&tag) else { continue };
            if (kind == Prop::Lamp && !opt.lamps) || (kind != Prop::Lamp && !opt.furniture) {
                continue;
            }
            let at = ev.world(p.at);
            if !ev.inside(at) || !blocked.free(at, 0.2, None, 0.0) {
                continue;
            }
            let heading = roads.and_then(|r| street_beside(r, at, 25.0)).map(|(_, _, h)| h).unwrap_or_else(|| chance(p.id, opt.seed, 31) * 360.0);
            if kind == Prop::Lamp {
                osm_lamps.push(at);
            }
            props.push(PropPlan { at, heading, kind });
        }
    }
    let Some(roads) = roads else { return (props, trees) };
    let net = &roads.net;
    for (si, s) in net.streets.iter().enumerate() {
        let len: f64 = s.axis.windows(2).map(|w| (w[1] - w[0]).length()).sum();
        if len < 8.0 {
            continue;
        }
        let clear = [junction_clear(roads, s.ends[0]), junction_clear(roads, s.ends[1])];
        let kept = |run: f64| run >= clear[0] && run <= len - clear[1];
        // the kerb: the roadway's edge (a divided street's outer carriageway edges)
        let kerb = s.width * 0.5 + s.median * 0.5;
        let walk = |side: usize| s.sidewalk[side].unwrap_or(if s.class >= 2 { 0.0 } else { 2.25 });
        // street lamps, on the sidewalk by the kerb: both sides of a wide or divided street,
        // else on one side (the right, in the street's direction); none where OSM has its own
        if opt.lamps {
            let theirs = osm_lamps.iter().filter(|q| s.axis.windows(2).any(|w| dist_to_segment(**q, w[0], w[1]) < net.corridor(si) + 6.0)).count();
            if let Some(step) = lamp_spacing(s.class, s.link).filter(|_| theirs < 2) {
                let both = s.median > 0.0 || s.width >= 12.0;
                for side in if both { vec![0usize, 1] } else { vec![1usize] } {
                    let sign = if side == 0 { -1.0 } else { 1.0 };
                    let line = crate::scatter::line::offset(&s.axis, sign * (kerb + 0.6));
                    // (every half step along the line: the right side takes the even ones, the
                    // left the odd ones, so the two sides are out of step as lamps are set)
                    for (k, (at, h)) in crate::scatter::line::along(&line, step * 0.5).into_iter().enumerate() {
                        if k % 2 != if both { side ^ 1 } else { 0 } {
                            continue;
                        }
                        if !kept(k as f64 * step * 0.5) || !ev.inside(at) || !blocked.free(at, 0.3, None, 0.8) {
                            continue;
                        }
                        // (its +y away from the street: the arm, on its -y, over the road)
                        props.push(PropPlan { at, heading: crate::roads::norm_deg(h + if side == 0 { 270.0 } else { 90.0 }), kind: Prop::Lamp });
                    }
                }
            }
        }
        // street trees: along residential streets, in the verge behind the sidewalk where
        // there is room between it and the houses
        if opt.street_trees && s.class == 1 && !s.link && !cat.trees.is_empty() {
            for side in [0usize, 1] {
                let sign = if side == 0 { -1.0 } else { 1.0 };
                let off = net.corridor(si).max(kerb + walk(side)) + 1.5;
                let line = crate::scatter::line::offset(&s.axis, sign * off);
                let step = 13.0;
                for (k, (at, _)) in crate::scatter::line::along(&line, step).into_iter().enumerate() {
                    let along = k as f64 * step;
                    let id = (si as i64) * 100_000 + side as i64 * 50_000 + k as i64;
                    let jitter = (chance(id, opt.seed, 41) - 0.5) * 3.0;
                    if !kept(along + jitter) || !ev.inside(at) || !blocked.free(at, 1.5, Some(0.3), 3.0) {
                        continue;
                    }
                    // (a lamp there already)
                    if props.iter().any(|p| p.kind == Prop::Lamp && (p.at - at).length() < 4.0) {
                        continue;
                    }
                    // (a street's trees one kind, planted together: about one height)
                    let h = (9.0 + chance(si as i64, opt.seed, 43) * 6.0) * (0.92 + 0.16 * chance(id, opt.seed, 46));
                    let Some((m, scale)) = cat.tree_for(h, Some(false), false, (chance(si as i64, opt.seed, 44) + 0.03 * chance(id, opt.seed, 44)).fract()) else { continue };
                    trees.push(TreePlan { at, rel: m.rel.clone(), scale, heading: chance(id, opt.seed, 45) * 360.0 });
                }
            }
        }
    }
    (props, trees)
}

/// A fence or a wall OSM draws as a line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Barrier {
    Fence,
    Wall,
}

impl Barrier {
    /// Words in a decoration spline's name that make it one of these.
    pub fn words(self) -> &'static [&'static str] {
        match self {
            Barrier::Fence => &["zaun", "fence", "gitter", "забор", "ограж"],
            Barrier::Wall => &["mauer", "wall", "стен"],
        }
    }
}

/// A fence or wall to lay along its line (world), kept off the roadways.
#[derive(Clone, Debug)]
pub struct BarrierPlan {
    pub kind: Barrier,
    pub line: Vec<DVec2>,
}

/// OSM's fences and walls, cut where they would cross a roadway (a gate, a mapping slip) and
/// to the map's area.
pub fn barriers(ev: &Evidence, roads: Option<&RoadPlan>) -> Vec<BarrierPlan> {
    let roadways: Vec<(Vec<DVec2>, f64)> = roads.map(|r| r.net.streets.iter().map(|s| (s.axis.clone(), s.width * 0.5 + s.median * 0.5)).collect()).unwrap_or_default();
    let road = index_lines(&roadways, 2.0);
    let mut out = Vec::new();
    for w in &ev.osm.ways {
        let kind = match w.tag("barrier") {
            "fence" | "railing" | "guard_rail" => Barrier::Fence,
            "wall" | "retaining_wall" | "city_wall" => Barrier::Wall,
            _ => continue,
        };
        let pts: Vec<DVec2> = w.pts.iter().map(|p| ev.world(*p)).collect();
        // (every metre along it looked at: a run ends where it meets a road or leaves the area)
        let mut run: Vec<DVec2> = Vec::new();
        let flush = |run: &mut Vec<DVec2>, out: &mut Vec<BarrierPlan>| {
            let len: f64 = run.windows(2).map(|q| (q[1] - q[0]).length()).sum();
            if run.len() >= 2 && len >= 3.0 {
                out.push(BarrierPlan { kind, line: crate::street_model::simplify(run, 0.15) });
            }
            run.clear();
        };
        for seg in pts.windows(2) {
            let n = ((seg[1] - seg[0]).length().ceil() as usize).max(1);
            for i in 0..=n {
                let q = seg[0].lerp(seg[1], i as f64 / n as f64);
                if !ev.inside(q) || !Blocked::clear_of(&road, q, 0.6) {
                    flush(&mut run, &mut out);
                } else if run.last().is_none_or(|l| (*l - q).length() > 1e-6) {
                    run.push(q);
                }
            }
        }
        flush(&mut run, &mut out);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_from_osm_and_sizes() {
        let t = |k: &'static str, v: &'static str| move |q: &str| if q == k { v.to_string() } else { String::new() };
        assert_eq!(Prop::of_osm(&t("highway", "street_lamp")), Some(Prop::Lamp));
        assert_eq!(Prop::of_osm(&t("amenity", "bench")), Some(Prop::Bench));
        assert_eq!(Prop::of_osm(&t("emergency", "fire_hydrant")), Some(Prop::Hydrant));
        assert_eq!(Prop::of_osm(&t("barrier", "bollard")), Some(Prop::Bollard));
        assert_eq!(Prop::of_osm(&t("amenity", "school")), None);
        assert!(Prop::Lamp.fits((0.4, 1.8, 8.0)));
        assert!(!Prop::Lamp.fits((10.0, 10.0, 8.0)), "a building is no lamp");
        assert!(Prop::Bench.fits((1.8, 0.6, 0.9)));
        assert!(!Prop::Bollard.fits((1.8, 0.6, 0.9)));
    }
}
