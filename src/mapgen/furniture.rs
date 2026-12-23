//! Street furniture and street trees: what a street has besides its roadway. The road
//! network designer places them on the designed streets (`openmapper_roadnet::props`): lamps
//! on the sidewalk just behind the kerb facing the road, trees in the verges, OSM's benches,
//! bins, hydrants, bollards and post boxes snapped off the roadway and turned to their street.
//! Here they are given models; fences and walls are cut off the roadways.

use glam::DVec2;
use openmapper_roadnet as rn;

use super::buildings::{chance, inside};
use super::catalogue::Catalogue;
use super::green::{Keep, TreePlan};
use super::roads::RoadPlan;
use super::{Evidence, Options};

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

/// A piece of street furniture to put: where, and `heading`: the heading from it towards its
/// street (the way a lamp's arm reaches out, a bench's seat faces the road); the model is
/// turned to it when put (see `lay`).
#[derive(Clone, Debug)]
pub struct PropPlan {
    pub at: DVec2,
    pub heading: f64,
    pub kind: Prop,
    pub mapped: bool,
}

/// The street furniture and street trees of the design, as the options ask: (props, street
/// trees). Nothing on a building or in water.
pub fn plan(ev: &Evidence, opt: &Options, cat: &Catalogue, roads: Option<&RoadPlan>, keep: &Keep) -> (Vec<PropPlan>, Vec<TreePlan>) {
    let _ = ev;
    let (mut props, mut trees) = (Vec::new(), Vec::new());
    let Some(r) = roads else { return (props, trees) };
    let blocked = |p: DVec2| keep.buildings.iter().chain(keep.water.iter()).any(|b| inside(b, p));
    // (a street tree's crown does not reach far into a wall: a row along a street that runs
    // by a wall keeps its trees a little nearer it than a tree of a wood or a yard does)
    let clear = super::green::WALL_CLEAR - 1.0;
    let by_wall = |p: DVec2| {
        keep.buildings.iter().any(|b| {
            let (lo, hi) = b.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, c), q| (a.min(*q), c.max(*q)));
            p.cmpge(lo - DVec2::splat(super::green::WALL_CLEAR)).all()
                && p.cmple(hi + DVec2::splat(super::green::WALL_CLEAR)).all()
                && (0..b.len()).any(|k| crate::roads::dist_to_segment(p, b[k], b[(k + 1) % b.len()]) < clear)
        })
    };
    for (i, p) in r.design.props.iter().enumerate() {
        if blocked(p.at) {
            continue;
        }
        let kind = match p.kind {
            rn::props::PropKind::Tree => {
                if !opt.street_trees || cat.trees.is_empty() || by_wall(p.at) {
                    continue;
                }
                // (a broadleaf street tree of the catalogue's, sized by the design's hint)
                let pick = chance(i as i64, opt.seed, 77);
                let height = 9.0 * p.scale.clamp(0.6, 1.4);
                let Some((m, scale)) = cat.tree_for(height, Some(false), false, pick).or_else(|| cat.tree_for(height, None, false, pick)) else { continue };
                trees.push(TreePlan { at: p.at, rel: m.rel.clone(), scale, heading: chance(i as i64, opt.seed, 78) * 360.0 });
                continue;
            }
            rn::props::PropKind::Lamp => Prop::Lamp,
            rn::props::PropKind::Bench => Prop::Bench,
            rn::props::PropKind::Bin => Prop::Bin,
            rn::props::PropKind::Bollard => Prop::Bollard,
            rn::props::PropKind::Hydrant => Prop::Hydrant,
            rn::props::PropKind::PostBox => Prop::PostBox,
            rn::props::PropKind::BikeStand => Prop::BikeRack,
        };
        if (kind == Prop::Lamp && !opt.lamps) || (kind != Prop::Lamp && !opt.furniture) {
            continue;
        }
        props.push(PropPlan { at: p.at, heading: p.heading, kind, mapped: p.mapped });
    }
    (props, trees)
}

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
    // (what the design paves: each street's band with its sidewalks, each junction's outline,
    // each path: a fence does not run down a sidewalk, and a path goes through it by a gate)
    let road = roads.map(|r| r.keepout()).unwrap_or_else(rn::props::Keepout::new);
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
                out.push(BarrierPlan { kind, line: rn::design::thin(run, 0.15) });
            }
            run.clear();
        };
        for seg in pts.windows(2) {
            let n = ((seg[1] - seg[0]).length().ceil() as usize).max(1);
            for i in 0..=n {
                let q = seg[0].lerp(seg[1], i as f64 / n as f64);
                if !ev.inside(q) || road.blocked(q, 0.3) {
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

