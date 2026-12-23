//! Buildings: each OSM footprint with its height (tags, else LiDAR, else what its kind usually
//! is), its use and roof, turned to face the nearest street, and the catalogue model whose ground
//! plan and height fit it best; where none fits well enough it is left to be made (an extruded
//! footprint with a roof, `crate::mapgen::lay`).

use glam::DVec2;

use super::catalogue::Catalogue;
use super::{Evidence, Options};
use crate::roads;

/// What a building is used for (its walls and roof follow).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Use {
    House,
    Apartments,
    Commercial,
    Industrial,
    Public,
    Garage,
    Church,
    Other,
}

/// The roof's shape, as OSM's `roof:shape` names it (`crate::building_gen` makes them).
pub use crate::building_gen::Shape as Roof;

/// Where a building's height came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeightFrom {
    Tags,
    Lidar,
    Usual,
}

/// A catalogue model put on a footprint.
#[derive(Clone, Debug)]
pub struct Placed {
    pub rel: String,
    /// Where its origin goes (world) and its heading (degrees).
    pub at: DVec2,
    pub heading: f64,
}

#[derive(Clone, Debug)]
pub struct BuildingPlan {
    pub osm_id: i64,
    /// Its footprint (world, counter-clockwise, not closed) and holes (courtyards).
    pub outline: Vec<DVec2>,
    pub holes: Vec<Vec<DVec2>>,
    /// Wall height to the eaves (m) and the roof's own height on top.
    pub height: f64,
    pub roof_height: f64,
    pub levels: u32,
    pub height_from: HeightFrom,
    pub usage: Use,
    pub roof: Roof,
    /// The way its front faces (degrees, OMSI headings): to the nearest street.
    pub heading: f64,
    /// The catalogue model put there; None: one is made.
    pub model: Option<Placed>,
    /// `building:colour` / `roof:colour` (sRGB), where OSM says.
    pub wall_colour: Option<[u8; 3]>,
    pub roof_colour: Option<[u8; 3]>,
    /// Where its walls start (`min_height`: a part over a passage), the way its roof slopes
    /// (`roof:direction`, degrees from north), its ridge across the long side
    /// (`roof:orientation=across`), what its roof is made of (`roof:material`).
    pub min_height: f64,
    pub roof_direction: Option<f64>,
    pub roof_across: bool,
    pub roof_material: String,
}

/// `roof:direction`: degrees, or a point of the compass.
fn direction(s: &str) -> Option<f64> {
    let s = s.trim();
    let points = ["N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW"];
    if let Some(i) = points.iter().position(|p| p.eq_ignore_ascii_case(s)) {
        return Some(i as f64 * 22.5);
    }
    s.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn num(s: &str) -> Option<f64> {
    s.trim().trim_end_matches('m').trim().replace(',', ".").parse::<f64>().ok().filter(|v| *v > 0.0)
}

pub fn usage_of(building: &str, amenity: &str, shop: &str) -> Use {
    match building {
        "house" | "detached" | "semidetached_house" | "bungalow" | "terrace" | "farm" | "cabin" | "villa" => Use::House,
        "apartments" | "residential" | "dormitory" => Use::Apartments,
        "commercial" | "retail" | "supermarket" | "office" | "hotel" => Use::Commercial,
        "industrial" | "warehouse" | "factory" | "manufacture" | "hangar" | "barn" | "farm_auxiliary" | "storage_tank" => Use::Industrial,
        "school" | "university" | "hospital" | "public" | "civic" | "government" | "train_station" | "kindergarten" | "college" => Use::Public,
        "garage" | "garages" | "carport" | "shed" | "hut" | "roof" | "service" | "transformer_tower" | "kiosk" => Use::Garage,
        "church" | "chapel" | "cathedral" | "mosque" | "temple" | "synagogue" => Use::Church,
        _ if !shop.is_empty() => Use::Commercial,
        _ if matches!(amenity, "school" | "hospital" | "townhall" | "library" | "kindergarten") => Use::Public,
        _ => Use::Other,
    }
}

/// A small utility building: a substation, a pump house, a kiosk, a shed with no use said.
pub fn is_booth(kind: &str, power: &str, man_made: &str, area: f64) -> bool {
    area < 90.0 && (matches!(kind, "service" | "transformer_tower" | "kiosk") || !power.is_empty() || matches!(man_made, "pumping_station" | "wastewater_plant" | "water_works") || (kind == "yes" && area < 30.0))
}

/// How high (to the eaves) a building of this use usually is, and its storeys.
pub fn usual_height(u: Use, area: f64) -> (f64, u32) {
    match u {
        Use::House => (6.0, 2),
        Use::Apartments => if area > 600.0 { (15.0, 5) } else { (12.0, 4) },
        Use::Commercial if area < 60.0 => (3.2, 1),
        Use::Commercial => (8.0, 2),
        Use::Industrial => (7.0, 1),
        Use::Public => (11.0, 3),
        Use::Garage => (2.6, 1),
        Use::Church => (14.0, 1),
        Use::Other => if area < 40.0 { (3.0, 1) } else if area > 400.0 { (12.0, 4) } else { (8.0, 2) },
    }
}

fn colour(s: &str) -> Option<[u8; 3]> {
    // (a list, "white;blue": the first is the walls' main colour)
    let s = s.split([';', ',']).next().unwrap_or("").trim().to_lowercase();
    if let Some(h) = s.strip_prefix('#') {
        if h.len() == 6 {
            let v = u32::from_str_radix(h, 16).ok()?;
            return Some([(v >> 16) as u8, (v >> 8) as u8, v as u8]);
        }
    }
    Some(match s.as_str() {
        "white" => [235, 232, 225],
        "grey" | "gray" => [150, 150, 150],
        "red" => [160, 60, 50],
        "brown" => [120, 80, 55],
        "yellow" => [226, 208, 150],
        "beige" => [215, 200, 170],
        "black" => [40, 40, 40],
        "blue" => [80, 100, 150],
        "green" => [90, 120, 80],
        "orange" => [210, 130, 60],
        "pink" => [220, 170, 170],
        _ => return None,
    })
}

pub fn area(poly: &[DVec2]) -> f64 {
    (0..poly.len()).map(|i| poly[i].perp_dot(poly[(i + 1) % poly.len()])).sum::<f64>() * 0.5
}

pub fn inside(poly: &[DVec2], p: DVec2) -> bool {
    let mut c = false;
    let n = poly.len();
    let mut j = n.saturating_sub(1);
    for i in 0..n {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            c = !c;
        }
        j = i;
    }
    c
}

/// Distance from `p` to the nearest edge of a polygon.
fn edge_dist(poly: &[DVec2], p: DVec2) -> f64 {
    (0..poly.len()).map(|i| roads::dist_to_segment(p, poly[i], poly[(i + 1) % poly.len()])).fold(f64::MAX, f64::min)
}

/// The height of a footprint on the LiDAR surface: what stands above the ground inside it, a
/// metre in from its walls (eaves, trees beside it left out), its 80th percentile, and the 98th
/// (the ridge). None where the surface does not cover it or too little stands there.
pub fn lidar_height(l: &crate::lidar::surface::Surface, poly: &[DVec2]) -> Option<(f64, f64)> {
    let (lo, hi) = poly.iter().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), p| (a.min(*p), b.max(*p)));
    let step = ((hi - lo).max_element() / 40.0).clamp(0.5, 2.0);
    let mut hs = Vec::new();
    let mut total = 0;
    let mut y = lo.y + step * 0.5;
    while y < hi.y {
        let mut x = lo.x + step * 0.5;
        while x < hi.x {
            let p = DVec2::new(x, y);
            if inside(poly, p) && edge_dist(poly, p) > 1.0 {
                total += 1;
                if let Some(h) = l.height_above_ground_at(p) {
                    if h > 1.5 {
                        hs.push(h as f64);
                    }
                }
            }
            x += step;
        }
        y += step;
    }
    // (most of it must stand: else the building is gone, or the cloud missed it)
    if total < 4 || hs.len() * 2 < total {
        return None;
    }
    hs.sort_by(|a, b| a.total_cmp(b));
    let q = |f: f64| hs[((hs.len() - 1) as f64 * f).round() as usize];
    Some((q(0.5), q(0.98)))
}

/// A small deterministic random number (0..1) from a building's id and the seed.
pub fn chance(id: i64, seed: u64, salt: u64) -> f64 {
    let mut x = (id as u64) ^ seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ salt.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 30;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^= x >> 31;
    (x >> 11) as f64 / (1u64 << 53) as f64
}

/// The heading its front faces: to the nearest street within 40 m (the street's side the
/// building is on), else along its own longest side.
fn front(c: DVec2, poly: &[DVec2], corridors: &[(Vec<DVec2>, f64)]) -> (f64, Option<f64>) {
    let mut best: Option<(f64, f64, f64)> = None;
    for (axis, half) in corridors {
        for w in axis.windows(2) {
            let d = roads::dist_to_segment(c, w[0], w[1]);
            if d < 40.0 + half && best.map_or(true, |b| d < b.0) {
                let h = roads::heading_of(w[1] - w[0]);
                let side = if (c - w[0]).dot(roads::right(h)) > 0.0 { 270.0 } else { 90.0 };
                best = Some((d, roads::norm_deg(h + side), *half));
            }
        }
    }
    match best {
        Some((d, h, half)) => (h, Some(d - half)),
        None => (crate::osm_buildings::own_heading(poly), None),
    }
}

/// The best model for a footprint (fitted along `heading`), its misfit; None: none comes near.
fn best_model(cat: &Catalogue, poly: &[DVec2], facing: f64, height: f64, known: bool, limit: f64, pick: f64) -> Option<Placed> {
    // Align with the walls even on a diagonal lot. Try both orientations,
    // facing the nearer street, and never fill a courtyard with a box.
    let axis = crate::osm_buildings::own_heading(poly);
    let mut fits = Vec::new();
    for angle in [axis, axis + 90.] {
        let heading = roads::norm_deg(if roads::signed_deg(angle - facing).abs() > 90. { angle + 180. } else { angle });
        let (centre, w, d) = crate::osm_buildings::footprint(poly, heading);
        if w.min(d) < 2. { continue; }
        for m in &cat.buildings {
            let Some(err) = crate::osm_buildings::misfit(m.size, (w, d, height), known) else { continue };
            if err > limit || m.size.0 > w + 0.5 || m.size.1 > d + 0.5 { continue; }
            let score = err + 0.1 * roads::signed_deg(heading - facing).abs() / 90.;
            fits.push((score, m, centre, heading));
        }
    }
    let best = fits.iter().map(|f| f.0).fold(f64::MAX, f64::min);
    fits.retain(|f| f.0 <= best + 0.06);
    let &(_, m, centre, heading) = fits.get((pick * fits.len() as f64) as usize)?;
    let at = centre - roads::right(heading) * m.centre.x - roads::dir(heading) * m.centre.y;
    Some(Placed { rel: m.rel.clone(), at, heading })
}

/// The buildings of the plan.
pub fn plan(ev: &Evidence, opt: &Options, cat: &Catalogue, corridors: &[(Vec<DVec2>, f64)]) -> Vec<BuildingPlan> {
    let mut out = Vec::new();
    let is_part = |a: &super::osm::Area| !a.tag("building:part").is_empty() && a.tag("building:part") != "no";
    // the parts of buildings (`building:part`: a tower, a dome, a lower wing, each of its own
    // height and roof), as blosm builds them: a building its parts cover is made of its parts
    // alone, its own outline left out
    let parts: Vec<(Vec<DVec2>, DVec2, f64)> = ev
        .osm
        .areas
        .iter()
        .filter(|a| is_part(a))
        .flat_map(|a| a.outer.iter().map(|r| r.iter().map(|p| ev.world(*p)).collect::<Vec<DVec2>>()))
        .filter(|r| r.len() >= 3)
        .map(|r| {
            let c = r.iter().copied().sum::<DVec2>() / r.len() as f64;
            let ar = area(&r).abs();
            (r, c, ar)
        })
        .collect();
    let covered = |poly: &[DVec2]| {
        let total = area(poly).abs();
        let by_parts: f64 = parts.iter().filter(|(_, c, _)| inside(poly, *c)).map(|p| p.2).sum();
        total > 0.0 && by_parts >= total * 0.5
    };
    // (a part takes its building's kind and colours where it has none of its own)
    // (every footprint's middle and area: a lone booth is told by having no building near)
    let all: Vec<(DVec2, f64)> = ev
        .osm
        .areas
        .iter()
        .filter(|a| !a.tag("building").is_empty() && a.tag("building") != "no")
        .flat_map(|a| a.outer.iter().map(|r| r.iter().map(|p| ev.world(*p)).collect::<Vec<DVec2>>()))
        .filter(|r| r.len() >= 3)
        .map(|r| (r.iter().copied().sum::<DVec2>() / r.len() as f64, area(&r).abs()))
        .collect();
    let parent_of = |c: DVec2| ev.osm.areas.iter().find(|b| !b.tag("building").is_empty() && b.tag("building") != "no" && b.outer.iter().any(|r| inside(&r.iter().map(|p| ev.world(*p)).collect::<Vec<_>>(), c)));
    for a in ev.osm.areas.iter().filter(|a| (!a.tag("building").is_empty() && a.tag("building") != "no") || is_part(a)) {
        // (parts underground or a roof over a petrol station's pumps stand on nothing here)
        if matches!(a.tag("location"), "underground") || num(a.tag("layer")).is_some_and(|l| l < 0.0) {
            continue;
        }
        let part = is_part(a) && (a.tag("building").is_empty() || a.tag("building") == "no");
        let holes: Vec<Vec<DVec2>> = a.inner.iter().map(|r| r.iter().map(|p| ev.world(*p)).collect()).collect();
        for ring in &a.outer {
            let mut poly: Vec<DVec2> = ring.iter().map(|p| ev.world(*p)).collect();
            if poly.len() < 3 {
                continue;
            }
            if area(&poly) < 0.0 {
                poly.reverse();
            }
            let ar = area(&poly);
            if ar < 6.0 {
                continue;
            }
            let c = poly.iter().copied().sum::<DVec2>() / poly.len() as f64;
            if !ev.inside(c) {
                continue;
            }
            if !part && !parts.is_empty() && covered(&poly) {
                continue;
            }
            let parent = if part { parent_of(c) } else { None };
            let tag = |k: &str| -> String {
                let own = a.tag(k);
                if !own.is_empty() || !part { own.to_string() } else { parent.map(|b| b.tag(k).to_string()).unwrap_or_default() }
            };
            let kind = if part && matches!(a.tag("building:part"), "yes" | "") { tag("building") } else if part { a.tag("building:part").to_string() } else { a.tag("building").to_string() };
            // (one standing in a road's way is a mapping error or a bridge's roof)
            if corridors.iter().any(|(ax, half)| ax.windows(2).any(|w| roads::dist_to_segment(c, w[0], w[1]) < half * 0.8)) {
                continue;
            }
            // a utility booth (a substation, a pump house, a kiosk) standing alone, away from
            // every house, reads as a stray box in a field: it is left out (one by houses stays,
            // a low plain block)
            let booth = is_booth(&kind, &tag("power"), &tag("man_made"), ar);
            // (a roof on posts over a car park or a petrol station's pumps: a slab up in the
            // air, as blosm makes it, not a box standing in the car park)
            let canopy = matches!(kind.as_str(), "roof" | "carport");
            if booth && !all.iter().any(|(q, qa)| *qa >= 100.0 && (*q - c).length() < 45.0) {
                continue;
            }
            let usage = usage_of(&kind, &tag("amenity"), &tag("shop"));
            let (uh, ul) = usual_height(usage, ar);
            let levels_tag = num(a.tag("building:levels")).map(|l| l.round() as u32);
            let roof_levels = num(a.tag("roof:levels")).unwrap_or(0.0);
            let roof_tag = a.tag("roof:shape");
            let tagged = num(a.tag("height")).map(|h| (h, num(a.tag("roof:height")).unwrap_or(0.0))).or_else(|| levels_tag.map(|l| (l as f64 * 3.0 + 0.5 + roof_levels * 2.5, roof_levels * 2.5)));
            let (total, roof_h, from) = match tagged {
                Some((h, r)) => (h, r, HeightFrom::Tags),
                None if booth => (3.2, 0.0, HeightFrom::Usual),
                None if canopy => (if ar > 150.0 { 5.0 } else { 2.9 }, 0.0, HeightFrom::Usual),
                None => match ev.lidar.as_ref().and_then(|l| lidar_height(l, &poly)) {
                    Some((mid, top)) => (top.max(mid), (top - mid).max(0.0), HeightFrom::Lidar),
                    None => (uh + if usage == Use::House { 3.0 } else { 0.0 }, if usage == Use::House { 3.0 } else { 0.0 }, HeightFrom::Usual),
                },
            };
            let roof = match Roof::from_osm(roof_tag) {
                Some(r) => r,
                // (a part says its roof where it has one: else it is flat, as blosm makes it)
                _ if part || booth || canopy => Roof::Flat,
                // (a ridge a LiDAR scan saw, else the kind's usual roof)
                _ if roof_h > 1.5 => Roof::Gabled,
                _ => match usage {
                    Use::House | Use::Church | Use::Garage if ar < 400.0 && from != HeightFrom::Lidar => Roof::Gabled,
                    _ => Roof::Flat,
                },
            };
            let roof_height = match roof {
                Roof::Flat => 0.0,
                _ if roof_h > 0.5 => roof_h,
                Roof::Dome | Roof::Onion => (crate::osm_buildings::footprint(&poly, 0.0).2.min(crate::osm_buildings::footprint(&poly, 0.0).1) * 0.5).clamp(1.5, 20.0),
                _ => (crate::osm_buildings::footprint(&poly, 0.0).2.min(crate::osm_buildings::footprint(&poly, 0.0).1) * 0.35).clamp(1.5, 5.0),
            };
            let height = (total - roof_height).max(2.2);
            let levels = levels_tag.unwrap_or_else(|| ((height / 3.0).round() as u32).max(1).max(if from == HeightFrom::Usual { ul } else { 1 }));
            let (heading, _) = front(c, &poly, corridors);
            let (_, w, d) = crate::osm_buildings::footprint(&poly, crate::osm_buildings::own_heading(&poly));
            // a catalogue model where one fits well (and the footprint is a plain block: an L or a
            // courtyard is made, a box would stick out of it)
            let blocky = ar / (w * d).max(1.0) > 0.8 && holes.is_empty() && !part && !canopy;
            let pick = chance(a.id, opt.seed, 1);
            let model = if blocky && opt.model_fit > 0.0 {
                best_model(cat, &poly, heading, total, from != HeightFrom::Usual, opt.model_fit, pick)
            } else {
                None
            };
            if model.is_none() && !opt.make_buildings {
                continue;
            }
            out.push(BuildingPlan {
                osm_id: a.id,
                outline: poly,
                holes: holes.clone(),
                height,
                roof_height,
                levels,
                height_from: from,
                usage,
                roof,
                heading,
                model,
                // (a booth with no colour said: the plastered white-grey they mostly are)
                wall_colour: colour(&tag("building:colour")).or(booth.then_some([214, 212, 204])),
                roof_colour: colour(&tag("roof:colour")),
                min_height: num(a.tag("min_height")).or_else(|| num(a.tag("building:min_level")).map(|l| l * 3.0)).unwrap_or(if canopy { height - 0.4 } else { 0.0 }).min(height - 0.3).max(0.0),
                roof_direction: direction(a.tag("roof:direction")),
                roof_across: a.tag("roof:orientation") == "across",
                roof_material: tag("roof:material"),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_heights_and_colours() {
        assert_eq!(usage_of("apartments", "", ""), Use::Apartments);
        assert_eq!(usage_of("yes", "", "bakery"), Use::Commercial);
        assert_eq!(usual_height(Use::Garage, 20.0).1, 1);
        assert_eq!(colour("#ff0000"), Some([255, 0, 0]));
        assert_eq!(colour("Grey"), Some([150, 150, 150]));
        assert_eq!(direction("SW"), Some(225.0));
        assert_eq!(direction("80"), Some(80.0));
        let sq = [DVec2::new(0.0, 0.0), DVec2::new(10.0, 0.0), DVec2::new(10.0, 10.0), DVec2::new(0.0, 10.0)];
        assert!((area(&sq) - 100.0).abs() < 1e-9);
        assert!(inside(&sq, DVec2::new(5.0, 5.0)) && !inside(&sq, DVec2::new(15.0, 5.0)));
        assert!(chance(5, 1, 1) != chance(6, 1, 1) && chance(5, 1, 1) == chance(5, 1, 1));
    }
}

#[test]
fn installed_model_must_fit_both_walls_after_rotation() {
    let mut cat = Catalogue::default();
    cat.buildings.push(super::catalogue::BuildingModel {
        rel: "house.sco".into(), size: (10., 20., 9.), centre: DVec2::ZERO,
    });
    let poly = [DVec2::ZERO, DVec2::new(20.,0.), DVec2::new(20.,10.), DVec2::new(0.,10.), DVec2::ZERO];
    let m = best_model(&cat, &poly, 0., 9., true, 0.55, 0.).unwrap();
    assert!(m.at.distance(DVec2::new(10., 5.)) < 0.01);
    assert!((m.heading % 180. - 90.).abs() < 0.01);
    cat.buildings[0].size.0 = 11.;
    assert!(best_model(&cat, &poly, 0., 9., true, 0.55, 0.).is_none());
}
