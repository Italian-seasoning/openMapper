//! The ground painted by what is there, as OSM's land use says: grass in parks, lawns and
//! meadows, forest floor in woods, fields on farmland, sand on beaches, gravel along railways
//! and on industrial yards. Each kind is painted with a ground texture of the installation
//! whose name says what it is, on a layer of its own (added to the map when it has none).

use glam::DVec2;

use super::Evidence;
use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Ground {
    Field,
    Grass,
    Forest,
    Sand,
    Gravel,
    Paving,
}

impl Ground {
    /// In the order they are painted (a later one over an earlier one).
    pub const ALL: [Ground; 6] = [Ground::Field, Ground::Gravel, Ground::Grass, Ground::Forest, Ground::Sand, Ground::Paving];

    /// What an OSM area's tags make its ground.
    pub fn of(tag: &dyn Fn(&str) -> String) -> Option<Ground> {
        // These are polygons, including plazas and separately mapped sidewalks.
        if matches!(tag("area:highway").as_str(), "pedestrian" | "footway" | "sidewalk")
            || matches!(tag("highway").as_str(), "pedestrian" | "footway") {
            // (a plaza up on a deck, a roof or a bridge, or under one, is not the ground's)
            if !on_ground(tag) {
                return None;
            }
            return match tag("surface").as_str() {
                "sand" => Some(Ground::Sand),
                "gravel" | "fine_gravel" | "compacted" => Some(Ground::Gravel),
                "grass" => Some(Ground::Grass),
                "dirt" | "earth" | "ground" | "unpaved" => None,
                _ => Some(Ground::Paving),
            };
        }
        let (landuse, natural, leisure) = (tag("landuse"), tag("natural"), tag("leisure"));
        Some(match (landuse.as_str(), natural.as_str(), leisure.as_str()) {
            ("forest", ..) | (_, "wood", _) | (_, "scrub", _) => Ground::Forest,
            ("farmland" | "allotments" | "vineyard" | "plant_nursery", ..) => Ground::Field,
            ("grass" | "meadow" | "village_green" | "recreation_ground" | "cemetery" | "orchard", ..) | (_, "grassland" | "heath", _) | (.., "park" | "garden" | "pitch" | "golf_course" | "playground" | "dog_park") => Ground::Grass,
            (_, "beach" | "sand", _) => Ground::Sand,
            ("railway" | "industrial" | "construction" | "brownfield" | "quarry" | "landfill", ..) | (_, "bare_rock" | "scree", _) => Ground::Gravel,
            _ => return None,
        })
    }

    /// Words in a ground texture's file name that make it this kind.
    pub fn words(self) -> &'static [&'static str] {
        match self {
            Ground::Field => &["acker", "feld", "field", "farm", "soil", "erde", "dirt"],
            Ground::Grass => &["grass", "gras", "wiese", "rasen", "lawn", "meadow"],
            Ground::Forest => &["waldboden", "forest", "wald", "laub", "moos", "moss", "leaves", "nadel"],
            Ground::Sand => &["sand", "strand", "beach"],
            Ground::Paving => &["gehweg", "pavement", "sidewalk", "pflaster", "footpath", "bstein", "trottoir", "бетон"],
            Ground::Gravel => &["schotter", "kies", "gravel", "splitt", "ballast"],
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Ground::Field => tr("fields", "поля"),
            Ground::Grass => tr("grass", "трава"),
            Ground::Forest => tr("forest floor", "лесная подстилка"),
            Ground::Sand => tr("sand", "песок"),
            Ground::Paving => tr("Footpaths", "Тротуары"),
            Ground::Gravel => tr("gravel", "щебень"),
        }
    }
}

/// Does an area lie on the ground (not on a bridge, a roof or an upper level, not indoors or
/// in a tunnel)?
fn on_ground(tag: &dyn Fn(&str) -> String) -> bool {
    // (every level it is on off the ground's: "0;1" has a part on it)
    let level_up = |k: &str| {
        let v: Vec<f64> = tag(k).split(';').filter_map(|v| v.trim().parse::<f64>().ok()).collect();
        !v.is_empty() && v.iter().all(|l| l.abs() >= 0.5)
    };
    !(matches!(tag("bridge").as_str(), "yes" | "viaduct")
        || matches!(tag("tunnel").as_str(), "yes" | "building_passage")
        || matches!(tag("covered").as_str(), "yes" | "arcade")
        || tag("indoor") == "yes"
        || matches!(tag("location").as_str(), "roof" | "rooftop" | "underground" | "indoor")
        || level_up("layer")
        || level_up("level"))
}

/// An area of one ground (world rings).
#[derive(Clone, Debug)]
pub struct GroundPlan {
    pub kind: Ground,
    pub outer: Vec<DVec2>,
    pub holes: Vec<Vec<DVec2>>,
}

impl GroundPlan {
    pub fn bbox(&self) -> (DVec2, DVec2) {
        self.outer.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), q| (a.min(*q), b.max(*q)))
    }

    pub fn contains(&self, p: DVec2) -> bool {
        super::buildings::inside(&self.outer, p) && !self.holes.iter().any(|h| super::buildings::inside(h, p))
    }
}

/// The areas of the map's box that have a ground of their own.
pub fn plan(ev: &Evidence) -> Vec<GroundPlan> {
    let mut out = Vec::new();
    for a in &ev.osm.areas {
        let tag = |k: &str| a.tag(k).to_string();
        let Some(kind) = Ground::of(&tag) else { continue };
        let holes: Vec<Vec<DVec2>> = a.inner.iter().map(|r| r.iter().map(|p| ev.world(*p)).collect()).collect();
        for r in &a.outer {
            let outer: Vec<DVec2> = r.iter().map(|p| ev.world(*p)).collect();
            if outer.len() < 3 {
                continue;
            }
            let g = GroundPlan { kind, outer, holes: holes.clone() };
            let (lo, hi) = g.bbox();
            if hi.x < ev.clip.0.x || hi.y < ev.clip.0.y || lo.x > ev.clip.1.x || lo.y > ev.clip.1.y {
                continue;
            }
            out.push(g);
        }
    }
    out.sort_by_key(|g| Ground::ALL.iter().position(|k| *k == g.kind));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grounds_from_tags() {
        let t = |k: &'static str, v: &'static str| move |q: &str| if q == k { v.to_string() } else { String::new() };
        assert_eq!(Ground::of(&t("area:highway", "footway")), Some(Ground::Paving));
        assert_eq!(Ground::of(&t("highway", "pedestrian")), Some(Ground::Paving));
        assert_eq!(Ground::of(&t("landuse", "forest")), Some(Ground::Forest));
        assert_eq!(Ground::of(&t("leisure", "park")), Some(Ground::Grass));
        assert_eq!(Ground::of(&t("landuse", "farmland")), Some(Ground::Field));
        assert_eq!(Ground::of(&t("landuse", "railway")), Some(Ground::Gravel));
        assert_eq!(Ground::of(&t("landuse", "residential")), None);
        // (a plaza on a roof or a deck is not painted on the ground)
        let roof = |q: &str| match q { "highway" => "pedestrian".to_string(), "area" => "yes".to_string(), "level" => "1".to_string(), _ => String::new() };
        assert_eq!(Ground::of(&roof), None);
        let bridge = |q: &str| match q { "highway" => "footway".to_string(), "bridge" => "yes".to_string(), _ => String::new() };
        assert_eq!(Ground::of(&bridge), None);
    }
}
