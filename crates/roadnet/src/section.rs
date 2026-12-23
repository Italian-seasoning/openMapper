//! Stage C — cross-sections and road styles. Each street gets a cross-section (lanes, their
//! width, median, kerbs, verges, sidewalks, markings, surfaces) from its tags, its kind, its
//! neighbourhood and the region's usual look; several *styles* per region so a town is not
//! made of one road.
//!
//! Owner: the cross-section agent. See `docs/roadnet.md` for the contract.
//!
//! How a section is made:
//!
//! 1. The street's **class of look** ([`StyleClass`]): motorways are `Highway`; trunk, primary
//!    and secondary roads `Main`; tertiary, unclassified, residential and living streets and
//!    busways `Street`; service roads `Service`; tracks `Track`; ring roads of roundabouts
//!    `Ring`. A main road or street that reads as a country road (fast and unlit, or with no
//!    sidewalks, or unpaved) is `Rural`.
//! 2. Its **style**: one of the region's styles of that class ([`style_catalogue`]), picked by
//!    `geom::hash01` over the street's name (else its `ref`, else its first way id) and the
//!    seed: one named street keeps one look along all its pieces; neighbours vary.
//! 3. **Lanes**: `lanes`/`lanes:forward|backward` > `width` / lane width (capped by the kind) >
//!    the region's usual lanes. **Lane width** from the kind's real range (the style says where
//!    in the range), or from `width`; never under the range.
//! 4. **Minimum kerb-to-kerb** widths are enforced (shoulders widened when short).
//! 5. **Median** of a divided street from the distance between its carriageways' axes.
//! 6. **Sides**: kerb, shoulder or parking strip, verge, sidewalk — OSM's sidewalk tags win
//!    over the style.
//! 7. **Markings** by class, region and style.
//!
//! Streets of one name and kind share what is measured over all their pieces (a `width` tag,
//! the carriageways' distance, a sidewalk's width), so their sections only differ where the
//! pieces' own tags say so (lanes, sidewalks, one-way).

use std::collections::BTreeMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::geom::{self, V2};
use crate::input::{Input, Region};
use crate::streets::{Ring, Sidewalk, Street, StreetNet};
use crate::topo::Kind;

/// How the two directions are parted.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Median {
    #[default]
    None,
    /// Painted hatching, level with the roadway.
    Painted,
    /// A raised strip with kerbs, paved.
    Kerbed,
    /// A raised strip with kerbs, grass (trees may stand on it when it is wide).
    Grass,
}

/// A line painted along the road.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Line {
    #[default]
    None,
    Dashed,
    Solid,
    Double,
    /// Dashed beside solid (overtaking from one side only).
    SolidDashed,
}

/// Road markings of a cross-section.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Markings {
    /// Between the two directions (undivided roads).
    pub centre: Line,
    /// Between lanes of one direction.
    pub lanes: Line,
    /// Along the roadway's edges.
    pub edges: Line,
    /// White, or yellow (North America's centre line).
    pub yellow_centre: bool,
}

/// What a surface is made of (the app picks a texture of the installation for each).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Surface {
    #[default]
    Asphalt,
    /// Older, patched, darker asphalt.
    AsphaltWorn,
    Concrete,
    /// Concrete slabs (yards, old roads).
    ConcreteSlabs,
    /// Cobbles / sett.
    Sett,
    PavingStones,
    Gravel,
    Grass,
    Dirt,
}

/// One side of the road, from the kerb out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Side {
    /// Paved shoulder / parking strip / gutter outside the outer lane, level with it (m).
    pub shoulder: f64,
    /// Kerb height (m); 0: no kerb (the roadway runs out into the verge).
    pub kerb: f64,
    /// A strip between the kerb and the sidewalk (grass, or gravel) (m, 0: none).
    pub verge: f64,
    pub verge_surface: Surface,
    /// The sidewalk (m, 0: none).
    pub sidewalk: f64,
    pub sidewalk_surface: Surface,
}

impl Side {
    /// From the roadway's edge (outside the shoulder) to the outer edge of everything (m).
    pub fn outside(&self) -> f64 {
        self.verge + self.sidewalk
    }
}

/// A street's cross-section, looking along its axis (from → to). Index 0 of the sides is the
/// left, 1 the right.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Section {
    /// Lanes running from → to, and to → from (0 for a one-way street).
    pub lanes_fwd: u8,
    pub lanes_back: u8,
    pub lane_width: f64,
    pub median: Median,
    /// The median's width between the two roadways (m, 0 when none).
    pub median_width: f64,
    pub sides: [Side; 2],
    pub surface: Surface,
    pub markings: Markings,
    /// The style it was made in (a name for the app and the logs: "msk-avenue", "de-street"…).
    pub style: String,
}

impl Section {
    /// Kerb to kerb (both roadways and the median between them, shoulders included).
    pub fn roadway_width(&self) -> f64 {
        (self.lanes_fwd + self.lanes_back) as f64 * self.lane_width + self.median_width + self.sides[0].shoulder + self.sides[1].shoulder
    }

    /// From the axis to the kerb on one side (0 left, 1 right). The axis is the middle of the
    /// median (or of the roadway when there is no median); a one-way street's axis is the
    /// middle of its roadway.
    pub fn kerb_offset(&self, side: usize) -> f64 {
        let half_lanes = (self.lanes_fwd + self.lanes_back) as f64 * self.lane_width * 0.5;
        half_lanes + self.median_width * 0.5 + self.sides[side].shoulder
    }

    /// From the axis to the outer edge of everything on one side.
    pub fn half_width(&self, side: usize) -> f64 {
        self.kerb_offset(side) + self.sides[side].outside()
    }

    /// Both sides' outer edges, apart.
    pub fn total_width(&self) -> f64 {
        self.half_width(0) + self.half_width(1)
    }

    /// The same section seen from the other end (sides swapped, lanes swapped).
    pub fn reversed(&self) -> Section {
        let mut s = self.clone();
        s.sides.swap(0, 1);
        std::mem::swap(&mut s.lanes_fwd, &mut s.lanes_back);
        s
    }
}


// ───────────────────────────── styles ─────────────────────────────

/// Which family of looks a street takes its style from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum StyleClass {
    /// Motorways (and trunk roads tagged `motorroad=yes`): hard shoulders, no kerbs, no
    /// sidewalks, a barrier or grass central reservation.
    Highway,
    /// Trunk, primary and secondary roads in town.
    Main,
    /// Tertiary, unclassified, residential and living streets, busways.
    Street,
    /// Service roads: yard drives, accesses, alleys.
    Service,
    /// A main road or street out of town (fast and unlit, no sidewalks, or unpaved).
    Rural,
    /// Tracks.
    Track,
    /// The ring road of a roundabout.
    Ring,
}

impl StyleClass {
    /// The class a kind of road takes its looks from in town.
    pub fn of(kind: Kind) -> StyleClass {
        match kind {
            Kind::Motorway => StyleClass::Highway,
            Kind::Trunk | Kind::Primary | Kind::Secondary => StyleClass::Main,
            Kind::Tertiary | Kind::Unclassified | Kind::Residential | Kind::LivingStreet | Kind::Busway => StyleClass::Street,
            Kind::Track => StyleClass::Track,
            _ => StyleClass::Service,
        }
    }

    pub const ALL: [StyleClass; 7] =
        [StyleClass::Highway, StyleClass::Main, StyleClass::Street, StyleClass::Service, StyleClass::Rural, StyleClass::Track, StyleClass::Ring];
}

/// A look of a road: everything about a cross-section that is not decided by the street's own
/// tags. Ranges `(min, max)` are picked from per street (deterministically), so two streets of
/// one style still differ a little.
#[derive(Clone, Debug, Serialize)]
pub struct Style {
    /// Unique, `<region prefix>-<what>` ("msk-avenue-grass-median"); [`Section::style`].
    pub name: &'static str,
    pub region: Region,
    pub class: StyleClass,
    /// What it looks like and where it is seen.
    pub about: &'static str,
    /// How common it is among its class's styles (relative).
    pub weight: f64,
    /// Where in the kind's lane width range its lanes are (0 narrowest, 1 widest).
    pub lane: f64,
    pub surface: Surface,
    /// Kerb height (m); 0: none.
    pub kerb: f64,
    /// Paved strip (gutter, edge strip, hard shoulder) outside the outer lane, each side (m).
    pub gutter: f64,
    /// Parking strip width (m) and on how many sides (0, 1, 2); goes into [`Side::shoulder`].
    pub parking: f64,
    pub parking_sides: u8,
    /// Verge (between kerb and sidewalk) width range and surface.
    pub verge: (f64, f64),
    pub verge_surface: Surface,
    /// Sidewalk width range and surface; on how many sides when OSM says nothing (0, 1, 2).
    pub sidewalk: (f64, f64),
    pub sidewalk_surface: Surface,
    pub sidewalk_sides: u8,
    /// The median a divided street of this style prefers, and the widths it suits (a median
    /// measured wider becomes grass, narrower kerbed or painted: see [`median_for`]).
    pub median: Median,
    pub median_width: (f64, f64),
    /// A painted median (width) put on an undivided two-way road of ≥ 2 lanes each way
    /// (0: none, the centre line parts them). North America's two-way left-turn lane.
    pub undivided_median: f64,
    /// Centre line with one lane each way, and with two or more.
    pub centre: Line,
    pub centre_wide: Line,
    pub edges: Line,
    pub lane_lines: Line,
    pub yellow_centre: bool,
    /// Street trees stand in its verges (or grass median).
    pub trees: bool,
}

impl Style {
    fn new(region: Region, class: StyleClass, name: &'static str, about: &'static str) -> Style {
        let urban_kerb = match region {
            Region::PostSoviet => 0.18,
            Region::British => 0.125,
            _ => 0.15,
        };
        let (kerb, gutter, sidewalk, sides, edges, median, mw) = match class {
            StyleClass::Highway => (0.0, 3.0, (0.0, 0.0), 0, Line::Solid, Median::Kerbed, (1.0, 5.0)),
            StyleClass::Main => (urban_kerb, 0.5, (3.0, 4.0), 2, Line::Solid, Median::Kerbed, (1.0, 6.0)),
            StyleClass::Street => (urban_kerb, 0.25, (2.0, 2.5), 2, Line::None, Median::Kerbed, (1.0, 4.0)),
            StyleClass::Service => (urban_kerb, 0.25, (1.0, 1.5), 1, Line::None, Median::Kerbed, (1.0, 3.0)),
            StyleClass::Rural => (0.0, 0.5, (0.0, 0.0), 0, Line::Solid, Median::Grass, (3.0, 20.0)),
            StyleClass::Track => (0.0, 0.0, (0.0, 0.0), 0, Line::None, Median::Grass, (3.0, 20.0)),
            StyleClass::Ring => (urban_kerb, 0.0, (2.0, 3.0), 2, Line::None, Median::None, (0.0, 0.0)),
        };
        Style {
            name,
            region,
            class,
            about,
            weight: 1.0,
            lane: 0.5,
            surface: if class == StyleClass::Track { Surface::Gravel } else { Surface::Asphalt },
            kerb,
            gutter,
            parking: 0.0,
            parking_sides: 0,
            verge: if matches!(class, StyleClass::Highway | StyleClass::Rural) { (1.5, 2.5) } else { (0.0, 0.0) },
            verge_surface: Surface::Grass,
            sidewalk,
            sidewalk_surface: Surface::Asphalt,
            sidewalk_sides: sides,
            median,
            median_width: mw,
            undivided_median: 0.0,
            centre: if matches!(class, StyleClass::Service | StyleClass::Track | StyleClass::Ring) { Line::None } else { Line::Dashed },
            centre_wide: if matches!(class, StyleClass::Service | StyleClass::Track | StyleClass::Ring) { Line::None } else { Line::Double },
            edges,
            lane_lines: Line::Dashed,
            yellow_centre: region == Region::NorthAmerica,
            trees: false,
        }
    }
    fn w(mut self, w: f64) -> Self {
        self.weight = w;
        self
    }
    fn lane(mut self, t: f64) -> Self {
        self.lane = t;
        self
    }
    fn surf(mut self, s: Surface) -> Self {
        self.surface = s;
        self
    }
    fn kerb(mut self, k: f64) -> Self {
        self.kerb = k;
        self
    }
    fn gutter(mut self, g: f64) -> Self {
        self.gutter = g;
        self
    }
    fn parking(mut self, w: f64, sides: u8) -> Self {
        self.parking = w;
        self.parking_sides = sides;
        self
    }
    fn verge(mut self, a: f64, b: f64, s: Surface) -> Self {
        self.verge = (a, b);
        self.verge_surface = s;
        self
    }
    fn walk(mut self, a: f64, b: f64, s: Surface, sides: u8) -> Self {
        self.sidewalk = (a, b);
        self.sidewalk_surface = s;
        self.sidewalk_sides = sides;
        self
    }
    fn median(mut self, m: Median, a: f64, b: f64) -> Self {
        self.median = m;
        self.median_width = (a, b);
        self
    }
    fn undivided(mut self, w: f64) -> Self {
        self.undivided_median = w;
        self
    }
    fn centre(mut self, one: Line, wide: Line) -> Self {
        self.centre = one;
        self.centre_wide = wide;
        self
    }
    fn edges(mut self, l: Line) -> Self {
        self.edges = l;
        self
    }
    fn trees(mut self) -> Self {
        self.trees = true;
        self
    }
}

/// Every style there is, all regions.
pub fn all_styles() -> &'static [Style] {
    static ALL: OnceLock<Vec<Style>> = OnceLock::new();
    ALL.get_or_init(build_catalogue)
}

/// The styles of one region (every class), in catalogue order.
pub fn style_catalogue(region: Region) -> Vec<Style> {
    all_styles().iter().filter(|s| s.region == region).cloned().collect()
}

/// A style by its name ([`Section::style`]): what the app reads for what a section does not
/// say (trees in the verge, parking strips, the look's description).
pub fn style_named(name: &str) -> Option<&'static Style> {
    all_styles().iter().find(|s| s.name == name)
}

fn styles_of(region: Region, class: StyleClass) -> impl Iterator<Item = &'static Style> {
    all_styles().iter().filter(move |s| s.region == region && s.class == class)
}

fn build_catalogue() -> Vec<Style> {
    use Line::*;
    use Median as M;
    use StyleClass::*;
    use Surface::*;
    let mut v = Vec::new();

    // ── PostSoviet (Moscow, St Petersburg, Minsk, Kyiv…) ──
    let r = Region::PostSoviet;
    let s = |c, n, a| Style::new(r, c, n, a);
    v.push(s(Highway, "ru-motorway-barrier", "MKAD-like: 3.75 m lanes, hard shoulders, a concrete barrier on a narrow paved central reservation, grass slopes.").median(M::Kerbed, 1.0, 5.0).verge(2.0, 4.0, Grass));
    v.push(s(Highway, "ru-motorway-grass", "Out-of-town federal motorway: wide grass central reservation, gravel-edged shoulders.").median(M::Grass, 5.0, 30.0).gutter(3.75).verge(2.5, 4.0, Grass));
    v.push(s(Main, "msk-avenue-grass-median", "Moscow prospekt: grass median with lime trees, wide grass verges with trees, granite kerbs 18 cm, paving-stone sidewalks 3–4.5 m.")
        .w(1.2).lane(0.5).median(M::Grass, 3.0, 30.0).verge(3.0, 6.0, Grass).walk(3.0, 4.5, PavingStones, 2).trees());
    v.push(s(Main, "msk-avenue-kerbed-median", "Moscow avenue with a narrow kerbed (paved) median with lamp posts, short grass verges, asphalt sidewalks.")
        .lane(0.3).median(M::Kerbed, 1.0, 6.0).verge(1.5, 2.5, Grass).walk(3.0, 4.0, Asphalt, 2).trees());
    v.push(s(Main, "msk-boulevard", "Boulevard: a very wide tree-lined grass median (a park strip), paving-stone sidewalks along the houses.")
        .w(0.6).lane(0.6).median(M::Grass, 8.0, 40.0).verge(1.0, 2.0, Grass).walk(3.5, 4.5, PavingStones, 2).trees());
    v.push(s(Main, "ru-main-road-worn", "Provincial main road: older patched asphalt, solid centre line, asphalt sidewalks right at the kerb, a painted median on wide undivided stretches.")
        .lane(0.0).surf(AsphaltWorn).gutter(0.25).walk(2.5, 3.5, Asphalt, 2).centre(Solid, Double).undivided(1.0).median(M::Kerbed, 1.0, 4.0));
    v.push(s(Street, "msk-street-asphalt", "Moscow residential street: 18 cm kerbs, asphalt sidewalks at the kerb, dashed centre line.")
        .w(1.2).lane(0.3).walk(2.0, 2.5, Asphalt, 2));
    v.push(s(Street, "msk-street-grass-verge", "Street between microdistricts: grass verges with trees between kerb and asphalt sidewalk.")
        .lane(0.5).verge(2.0, 4.0, Grass).walk(2.0, 3.0, Asphalt, 2).trees());
    v.push(s(Street, "msk-street-paving", "Renovated (\"My Street\") street: granite kerbs, wide paving-stone sidewalks, narrow verges.")
        .lane(0.7).verge(1.0, 1.5, Grass).walk(2.5, 3.5, PavingStones, 2).trees());
    v.push(s(Street, "ru-street-worn-unmarked", "Old residential street: worn asphalt, no markings, narrow asphalt sidewalks beyond grass.")
        .w(0.8).lane(0.0).surf(AsphaltWorn).kerb(0.15).verge(1.0, 3.0, Grass).walk(1.5, 2.0, Asphalt, 2).centre(None, Dashed));
    v.push(s(Service, "msk-yard-drive", "Yard drive between housing blocks: 18 cm kerbs, asphalt sidewalks both sides, no markings.")
        .w(1.4).lane(0.0).walk(1.5, 2.25, Asphalt, 2));
    v.push(s(Service, "msk-yard-drive-parking", "Yard drive with cars parked along one side, asphalt sidewalks both sides.")
        .w(1.0).lane(0.0).parking(2.0, 1).walk(1.5, 2.0, Asphalt, 2));
    v.push(s(Service, "msk-yard-drive-verge", "Yard drive along a housing block: a lawn strip at the kerb, a paving-stone sidewalk on the houses' side.")
        .w(0.8).lane(0.0).verge(1.0, 2.0, Grass).walk(1.5, 2.0, PavingStones, 1));
    v.push(s(Service, "msk-yard-drive-lawn", "Yard drive with kerbs straight onto lawns, no sidewalk.")
        .w(0.4).lane(0.3).kerb(0.15).walk(0.0, 0.0, Asphalt, 0).verge(1.0, 2.0, Grass));
    v.push(s(Service, "ru-yard-concrete-slabs", "Garage or industrial access of concrete slabs, no kerb, grass edges.")
        .w(0.3).lane(0.5).surf(ConcreteSlabs).kerb(0.0).gutter(0.0).walk(0.0, 0.0, Asphalt, 0).verge(1.0, 2.0, Grass));
    v.push(s(Rural, "ru-rural-road", "Country road: no kerbs, gravel-edged asphalt with edge lines, grass verges and ditches.").gutter(0.75).verge(1.5, 3.0, Grass));
    v.push(s(Rural, "ru-rural-road-worn", "Village road: worn asphalt, no edge lines, grass edges.").surf(AsphaltWorn).gutter(0.25).edges(None).verge(1.0, 2.0, Grass));
    v.push(s(Track, "ru-track-dirt", "Field or forest track: dirt, no kerbs.").surf(Dirt).verge(0.5, 1.0, Grass));
    v.push(s(Ring, "ru-ring", "Roundabout ring: 18 cm kerbs, asphalt sidewalk round the outside, a grassy island.").walk(2.5, 3.0, Asphalt, 2).verge(1.0, 2.0, Grass));

    // ── Central Europe (Berlin, Vienna, Warsaw, Prague…) ──
    let r = Region::CentralEurope;
    let s = |c, n, a| Style::new(r, c, n, a);
    v.push(s(Highway, "de-autobahn", "Autobahn: hard shoulders, a narrow grass central reservation with steel barriers.").gutter(3.0).median(M::Grass, 3.0, 12.0));
    v.push(s(Main, "de-hauptstrasse-parking", "Berlin main street: parking strips on both sides, sett tree verges, slab sidewalks, a kerbed median when divided.")
        .w(1.2).parking(2.0, 2).verge(1.5, 2.5, Sett).walk(3.0, 4.0, PavingStones, 2).median(M::Kerbed, 1.5, 6.0).trees());
    v.push(s(Main, "de-allee-grass-median", "Allee: a tree-lined grass median, grass verges with trees, wide slab sidewalks.")
        .lane(0.4).median(M::Grass, 3.0, 30.0).verge(2.0, 3.0, Grass).walk(3.0, 4.0, PavingStones, 2).trees());
    v.push(s(Main, "de-ausfallstrasse", "Arterial out of the centre: cycle strip at the kerb, grass verges, asphalt sidewalks, a kerbed median.")
        .lane(0.6).gutter(1.5).verge(2.0, 4.0, Grass).walk(2.5, 3.5, Asphalt, 2).median(M::Kerbed, 1.5, 4.0));
    v.push(s(Street, "de-wohnstrasse-parking", "Residential street (Altbau): parked cars both sides, sett strips with trees at the kerb, slab sidewalks, no centre line.")
        .w(1.3).lane(0.0).parking(2.0, 2).verge(1.5, 2.0, Sett).walk(2.0, 3.0, PavingStones, 2).centre(None, Dashed).trees());
    v.push(s(Street, "de-strasse-tree-verge", "Suburban street: grass verges with trees, slab sidewalks, dashed centre line.")
        .lane(0.5).verge(2.0, 3.0, Grass).walk(2.0, 2.5, PavingStones, 2).trees());
    v.push(s(Street, "de-altstadt-sett", "Old-town street: sett roadway, low granite kerbs, paved sidewalks, no markings.")
        .w(0.7).lane(0.3).surf(Sett).kerb(0.12).walk(1.5, 2.5, PavingStones, 2).centre(None, None));
    v.push(s(Street, "de-siedlung-plain", "Post-war estate street: asphalt, parking on one side, asphalt sidewalks, no centre line.")
        .lane(0.3).parking(2.0, 1).verge(0.5, 1.0, Grass).walk(2.0, 2.5, Asphalt, 2).centre(None, Dashed));
    v.push(s(Service, "de-zufahrt-paving", "Access drive of concrete paving blocks, low kerbs, no sidewalk.")
        .lane(0.3).surf(PavingStones).kerb(0.08).walk(0.0, 0.0, PavingStones, 0).verge(0.5, 1.0, Grass));
    v.push(s(Service, "de-hof-asphalt", "Courtyard / estate drive: asphalt, kerbs, a narrow slab sidewalk on one side.")
        .w(1.2).lane(0.0).walk(1.2, 1.5, PavingStones, 1));
    v.push(s(Service, "de-zufahrt-parking", "Drive past a row of parked cars, grass beyond.")
        .lane(0.0).parking(2.0, 1).walk(0.0, 0.0, Asphalt, 0).verge(1.0, 2.0, Grass));
    v.push(s(Rural, "de-landstrasse", "Landstraße: edge lines, grass banquettes; often an avenue of trees.").gutter(0.5).verge(1.5, 3.0, Grass).trees());
    v.push(s(Track, "de-feldweg", "Feldweg: gravel, grass edges.").surf(Gravel).verge(0.5, 1.0, Grass));
    v.push(s(Ring, "de-kreisel", "Kreisverkehr: kerbs, slab sidewalk round the outside.").walk(2.0, 3.0, PavingStones, 2).verge(1.0, 2.0, Grass));

    // ── Southern Europe (France, Spain, Italy…) ──
    let r = Region::SouthernEurope;
    let s = |c, n, a| Style::new(r, c, n, a);
    v.push(s(Highway, "fr-autoroute", "Autoroute: hard shoulders, a concrete barrier (GBA) on a paved central reservation.").gutter(3.0).median(M::Kerbed, 1.0, 5.0).edges(Dashed));
    v.push(s(Main, "fr-boulevard-plane-trees", "Boulevard: plane trees in gravel (stabilisé) verges, asphalt sidewalks, a grass median when divided; dashed edge lines.")
        .w(1.1).median(M::Grass, 3.0, 20.0).verge(2.0, 3.0, Gravel).walk(3.0, 4.0, Asphalt, 2).edges(Dashed).trees());
    v.push(s(Main, "fr-avenue-kerbed-median", "Suburban avenue between roundabouts: kerbed paved median, grass verges, asphalt sidewalks.")
        .lane(0.3).median(M::Kerbed, 1.5, 5.0).verge(1.0, 2.0, Grass).walk(2.5, 3.0, Asphalt, 2).edges(Dashed));
    v.push(s(Main, "fr-route-urbaine", "Town through-road: parking on one side, paved sidewalks at the kerb.")
        .lane(0.2).parking(2.0, 1).walk(2.5, 3.5, PavingStones, 2).edges(Dashed));
    v.push(s(Street, "fr-rue-parking", "Town street: parking on one side, narrow asphalt sidewalks, no centre line.")
        .w(1.2).lane(0.0).parking(2.0, 1).walk(1.5, 2.5, Asphalt, 2).centre(None, Dashed));
    v.push(s(Street, "fr-lotissement", "Housing estate street: grass verges, concrete sidewalks, no markings.")
        .lane(0.3).verge(1.0, 2.0, Grass).walk(1.5, 2.0, Concrete, 2).centre(None, Dashed).trees());
    v.push(s(Street, "it-via-paving", "Mediterranean street: paving-stone sidewalks, dashed centre line, no verge.")
        .lane(0.5).walk(2.0, 3.0, PavingStones, 2));
    v.push(s(Street, "fr-rue-pavee", "Old-town street: sett roadway, narrow paved sidewalks.")
        .w(0.6).lane(0.0).surf(Sett).walk(1.5, 2.0, PavingStones, 2).centre(None, None));
    v.push(s(Service, "fr-impasse", "Cul-de-sac drive: asphalt, kerbs, a sidewalk on one side.").w(1.2).lane(0.0).walk(1.2, 1.5, Asphalt, 1));
    v.push(s(Service, "fr-acces-parking", "Car park access: parking along one side, no sidewalk.").lane(0.0).parking(2.0, 1).walk(0.0, 0.0, Asphalt, 0).verge(0.5, 1.0, Grass));
    v.push(s(Service, "fr-voie-gravel-verge", "Service road with gravel edges and no kerb.").lane(0.3).kerb(0.0).walk(0.0, 0.0, Asphalt, 0).verge(1.0, 2.0, Gravel));
    v.push(s(Rural, "fr-route-departementale", "Route départementale: dashed edge lines, grass verges.").gutter(0.5).edges(Dashed).verge(1.5, 3.0, Grass));
    v.push(s(Track, "fr-chemin", "Chemin rural: gravel.").surf(Gravel).verge(0.5, 1.0, Grass));
    v.push(s(Ring, "fr-giratoire", "Giratoire: kerbs, asphalt sidewalk round the outside, a planted island.").walk(2.0, 2.5, Asphalt, 2).verge(1.0, 2.0, Grass));

    // ── British (the UK and Ireland: left-hand traffic, mirrored by the app) ──
    let r = Region::British;
    let s = |c, n, a| Style::new(r, c, n, a);
    v.push(s(Highway, "uk-motorway", "Motorway: hard shoulders, a concrete central reservation barrier, grass embankments.").gutter(3.3).median(M::Kerbed, 1.0, 4.0).verge(2.0, 4.0, Grass));
    v.push(s(Main, "uk-grid-road-grass", "Dual carriageway grid road (Milton Keynes): wide planted grass median and verges, no footways (paths run apart).")
        .w(1.0).lane(0.5).median(M::Grass, 3.0, 40.0).verge(3.0, 6.0, Grass).walk(0.0, 0.0, Asphalt, 0).trees());
    v.push(s(Main, "uk-a-road-urban", "Urban A road: asphalt footways, narrow grass verges, dashed centre line, edge lines.")
        .lane(0.2).verge(0.5, 1.5, Grass).walk(2.0, 3.0, Asphalt, 2).centre(Dashed, Double));
    v.push(s(Main, "uk-high-street", "High street: wide paving-slab footways, a loading bay on one side, kerbed median when divided.")
        .lane(0.0).parking(2.0, 1).walk(3.0, 4.5, PavingStones, 2).median(M::Kerbed, 1.0, 3.0));
    v.push(s(Street, "uk-estate-road", "Estate road: grass verges with trees, asphalt footways, no centre line.")
        .w(1.2).lane(0.3).verge(1.0, 2.5, Grass).walk(1.8, 2.0, Asphalt, 2).centre(None, Dashed).trees());
    v.push(s(Street, "uk-terrace-street", "Terraced street: cars parked both sides, paving-slab footways at the kerb, no markings.")
        .lane(0.0).parking(2.0, 2).walk(1.8, 2.2, PavingStones, 2).centre(None, Dashed));
    v.push(s(Street, "uk-street-centre-line", "Through street: dashed centre line, asphalt footways at the kerb.").lane(0.5).walk(2.0, 2.5, Asphalt, 2));
    v.push(s(Service, "uk-cul-de-sac-block-paving", "Shared-surface cul-de-sac of block paving, low kerbs, a footway on one side.")
        .w(1.2).lane(0.3).surf(PavingStones).kerb(0.06).walk(1.2, 1.5, PavingStones, 1));
    v.push(s(Service, "uk-access-road", "Access road: asphalt, kerbs, grass both sides, no footway.").lane(0.0).walk(0.0, 0.0, Asphalt, 0).verge(1.0, 2.0, Grass));
    v.push(s(Service, "uk-service-footway", "Service road with a footway on one side.").lane(0.0).walk(1.5, 1.8, Asphalt, 1));
    v.push(s(Rural, "uk-country-lane", "Country lane: no kerbs, grass verges and hedges, no edge lines.").gutter(0.25).edges(None).verge(1.0, 2.0, Grass));
    v.push(s(Rural, "uk-a-road-rural", "Rural A road: edge lines, grass verges.").gutter(0.75).verge(1.5, 3.0, Grass));
    v.push(s(Track, "uk-track", "Farm track: gravel.").surf(Gravel).verge(0.5, 1.0, Grass));
    v.push(s(Ring, "uk-roundabout", "Roundabout: kerbs, a footway round the outside, a grass island.").walk(2.0, 2.0, Asphalt, 2).verge(1.0, 3.0, Grass));

    // ── North America ──
    let r = Region::NorthAmerica;
    let s = |c, n, a| Style::new(r, c, n, a);
    v.push(s(Highway, "us-interstate", "Interstate: wide paved shoulders, a wide grass median.").gutter(3.0).median(M::Grass, 6.0, 40.0).verge(3.0, 6.0, Grass));
    v.push(s(Main, "us-arterial-twltl", "Suburban arterial: double yellow centre, a two-way left-turn lane on 4-lane stretches, grass strips, concrete sidewalks.")
        .w(1.2).lane(0.5).undivided(3.6).verge(1.5, 3.0, Grass).walk(1.5, 2.0, Concrete, 2).median(M::Kerbed, 1.2, 6.0));
    v.push(s(Main, "us-boulevard-grass-median", "Boulevard: a grass median with trees, grass parkways with trees, concrete sidewalks.")
        .lane(0.6).median(M::Grass, 3.0, 30.0).verge(2.0, 4.0, Grass).walk(1.5, 2.5, Concrete, 2).trees());
    v.push(s(Main, "us-downtown-avenue", "Downtown avenue: parking lanes both sides, wide concrete sidewalks at the kerb.")
        .lane(0.3).parking(2.4, 2).walk(3.0, 4.5, Concrete, 2).median(M::Kerbed, 1.2, 4.0));
    v.push(s(Street, "us-suburb-parkway", "Suburban street: no markings, a grass parkway with trees, a 1.5 m concrete sidewalk.")
        .w(1.3).lane(0.5).verge(1.5, 3.0, Grass).walk(1.5, 1.5, Concrete, 2).centre(None, Double).trees());
    v.push(s(Street, "us-residential-parking", "Older residential street: parking both sides, concrete sidewalks with a narrow grass strip.")
        .lane(0.3).parking(2.4, 2).verge(0.75, 1.5, Grass).walk(1.5, 2.0, Concrete, 2).centre(None, Double));
    v.push(s(Street, "us-suburb-no-sidewalk", "Cul-de-sac suburb: rolled kerbs onto lawns, no sidewalks.")
        .w(0.8).lane(0.7).kerb(0.1).verge(3.0, 5.0, Grass).walk(0.0, 0.0, Concrete, 0).centre(None, Double));
    v.push(s(Street, "us-collector-yellow", "Collector street: dashed yellow centre line, concrete sidewalks at the kerb.").lane(0.5).walk(1.5, 2.0, Concrete, 2));
    v.push(s(Service, "us-alley-concrete", "Alley: concrete, no kerbs, no sidewalk.").lane(0.0).surf(Concrete).kerb(0.0).walk(0.0, 0.0, Concrete, 0).verge(0.5, 1.0, Gravel));
    v.push(s(Service, "us-driveway-asphalt", "Private drive or access: asphalt, kerbs, lawns.").w(1.2).lane(0.3).walk(0.0, 0.0, Concrete, 0).verge(1.0, 2.0, Grass));
    v.push(s(Service, "us-plaza-access", "Shopping plaza access: kerbs, a concrete sidewalk on one side.").lane(0.5).walk(1.5, 2.0, Concrete, 1));
    v.push(s(Rural, "us-county-road", "County road: yellow centre line, white edge lines, gravel shoulders.").gutter(1.0).verge(1.5, 3.0, Grass).centre(SolidDashed, Double));
    v.push(s(Track, "us-dirt-road", "Dirt road.").surf(Dirt).verge(0.5, 1.0, Grass));
    v.push(s(Ring, "us-roundabout", "Roundabout: kerbs, a concrete sidewalk round the outside.").walk(1.5, 2.0, Concrete, 2).verge(1.0, 2.0, Grass));

    // ── Generic (anywhere else) ──
    let r = Region::Generic;
    let s = |c, n, a| Style::new(r, c, n, a);
    v.push(s(Highway, "gen-motorway", "Motorway: hard shoulders, a barrier on a paved central reservation.").median(M::Kerbed, 1.0, 5.0).verge(2.0, 3.0, Grass));
    v.push(s(Main, "gen-avenue-grass", "Avenue with a grass median and tree verges, paved sidewalks.")
        .median(M::Grass, 3.0, 20.0).verge(2.0, 3.0, Grass).walk(3.0, 4.0, PavingStones, 2).trees());
    v.push(s(Main, "gen-main-verge", "Main road with grass verges and asphalt sidewalks.").lane(0.3).verge(1.0, 2.0, Grass).walk(3.0, 3.5, Asphalt, 2));
    v.push(s(Main, "gen-main-plain", "Main road with sidewalks at the kerb and a parking strip on one side.").lane(0.2).parking(2.0, 1).walk(3.0, 4.0, PavingStones, 2));
    v.push(s(Street, "gen-street", "Street: asphalt sidewalks at the kerb, dashed centre line.").w(1.2).lane(0.3).walk(2.0, 2.5, Asphalt, 2));
    v.push(s(Street, "gen-street-verge", "Street with grass verges and trees, no centre line.").lane(0.5).verge(1.5, 2.5, Grass).walk(2.0, 2.5, PavingStones, 2).centre(None, Dashed).trees());
    v.push(s(Street, "gen-street-parking", "Street with parking on both sides, paved sidewalks.").lane(0.0).parking(2.0, 2).walk(2.0, 3.0, PavingStones, 2).centre(None, Dashed));
    v.push(s(Service, "gen-service", "Service drive with a sidewalk on one side.").w(1.2).lane(0.0).walk(1.0, 1.5, Asphalt, 1));
    v.push(s(Service, "gen-service-lawn", "Service drive with kerbs onto grass.").lane(0.3).walk(0.0, 0.0, Asphalt, 0).verge(1.0, 2.0, Grass));
    v.push(s(Service, "gen-service-paving", "Paved access with low kerbs.").lane(0.3).surf(PavingStones).kerb(0.08).walk(0.0, 0.0, Asphalt, 0).verge(0.5, 1.0, Grass));
    v.push(s(Rural, "gen-rural-road", "Country road: edge lines, grass verges.").gutter(0.5).verge(1.5, 3.0, Grass));
    v.push(s(Track, "gen-track", "Track: gravel.").surf(Gravel).verge(0.5, 1.0, Grass));
    v.push(s(Ring, "gen-roundabout", "Roundabout: kerbs, sidewalk round the outside.").walk(2.0, 2.5, PavingStones, 2).verge(1.0, 2.0, Grass));
    v
}

// ───────────────────────────── rules ─────────────────────────────

/// The real range of lane widths of a kind of road (m), by region.
pub fn lane_range(kind: Kind, region: Region) -> (f64, f64) {
    let (lo, hi): (f64, f64) = match kind {
        Kind::Motorway => (3.75, 3.75),
        Kind::Trunk | Kind::Primary | Kind::Secondary => (3.5, 3.75),
        Kind::Tertiary | Kind::Busway => (3.25, 3.5),
        Kind::Unclassified | Kind::Residential => (3.0, 3.25),
        Kind::LivingStreet | Kind::Service => (2.75, 3.0),
        Kind::Track => (1.75, 1.75),
        _ => (2.75, 3.0),
    };
    if region == Region::NorthAmerica && !matches!(kind, Kind::Motorway | Kind::Track) {
        // 11–12 ft lanes.
        let lo2 = (lo + 0.25).min(3.65);
        (lo2, (hi + 0.35).min(3.75).max(lo2))
    } else {
        (lo, hi)
    }
}

/// The least kerb-to-kerb width (m) of a road of a kind: two-way, and one-way (one
/// carriageway of a divided road included).
pub fn min_roadway(kind: Kind) -> (f64, f64) {
    match kind {
        Kind::Motorway | Kind::Trunk | Kind::Primary | Kind::Secondary => (7.0, 5.0),
        Kind::Tertiary | Kind::Busway => (6.5, 4.5),
        Kind::Unclassified | Kind::Residential => (6.0, 4.5),
        Kind::LivingStreet => (5.5, 4.0),
        Kind::Track => (3.0, 3.0),
        _ => (5.5, 4.0),
    }
}

/// The region's usual lanes in each direction of a kind of road.
pub fn usual_lanes(kind: Kind, region: Region, divided: bool, link: bool) -> u8 {
    if link {
        return 1;
    }
    use Region::*;
    match kind {
        Kind::Motorway => match region {
            PostSoviet | NorthAmerica | British => 3,
            _ => 2,
        },
        Kind::Trunk => match region {
            PostSoviet => 3,
            _ => 2,
        },
        Kind::Primary => match region {
            PostSoviet => if divided { 3 } else { 2 },
            NorthAmerica => 2,
            _ => if divided { 2 } else { 1 },
        },
        Kind::Secondary => match region {
            PostSoviet | NorthAmerica => 2,
            _ => if divided { 2 } else { 1 },
        },
        Kind::Tertiary if divided && region == PostSoviet => 2,
        _ => 1,
    }
}

fn max_lanes(kind: Kind) -> u8 {
    match kind {
        Kind::Motorway => 8,
        Kind::Trunk | Kind::Primary => 6,
        Kind::Secondary => 4,
        Kind::Tertiary | Kind::Busway => 3,
        Kind::Unclassified | Kind::Residential => 2,
        _ => 1,
    }
}

/// The most there is outside one kerb (verge + sidewalk), unless OSM maps a wider sidewalk (m).
pub const OUTSIDE_CAP: f64 = 6.0;

/// What a `surface=*` value is drawn as (None: not known, the style decides).
pub fn surface_of(tag: &str) -> Option<Surface> {
    Some(match tag {
        "asphalt" | "chipseal" | "paved" => Surface::Asphalt,
        "concrete" => Surface::Concrete,
        "concrete:plates" | "concrete:lanes" => Surface::ConcreteSlabs,
        "paving_stones" | "paving_stones:30" | "bricks" | "brick" | "interlock" => Surface::PavingStones,
        "sett" | "cobblestone" | "unhewn_cobblestone" | "cobblestone:flattened" | "stone" => Surface::Sett,
        "gravel" | "fine_gravel" | "compacted" | "pebblestone" | "unpaved" | "rock" => Surface::Gravel,
        "grass" | "grass_paver" => Surface::Grass,
        "dirt" | "ground" | "earth" | "mud" | "sand" | "soil" => Surface::Dirt,
        _ => return None,
    })
}

fn unpaved(s: Surface) -> bool {
    matches!(s, Surface::Gravel | Surface::Grass | Surface::Dirt)
}

/// The median a divided street gets: `m` is the room measured between its two roadways (the
/// distance between the carriageways' axes less half of each roadway). The style's median
/// when it fits its widths; wider than a kerbed median suits → grass; too narrow for grass
/// (< 3 m) → kerbed; too narrow for a kerbed one (< 1 m) → painted. The width is the measured
/// one, kept within what the kind of median can be (kerbed ≥ 1, grass ≥ 3, painted 0.5–3,
/// nothing over 40).
pub fn median_for(style: &Style, m: f64) -> (Median, f64) {
    let m = if m.is_finite() { m } else { 0.0 };
    let mut kind = match style.median {
        Median::None => Median::Kerbed,
        k => k,
    };
    if kind == Median::Painted && m > style.median_width.1.max(2.5) {
        kind = Median::Kerbed;
    }
    if kind == Median::Kerbed && m > style.median_width.1.max(6.0) {
        kind = Median::Grass;
    }
    if kind == Median::Grass && m < 3.0 {
        kind = Median::Kerbed;
    }
    if kind == Median::Kerbed && m < 1.0 {
        kind = Median::Painted;
    }
    let w = match kind {
        Median::Painted => m.clamp(0.5, 3.0),
        Median::Kerbed => m.clamp(1.0, 40.0),
        Median::Grass => m.clamp(3.0, 40.0),
        Median::None => 0.0,
    };
    (kind, q(w, 0.05))
}

fn q(x: f64, step: f64) -> f64 {
    (x / step).round() * step
}

fn pick(range: (f64, f64), u: f64) -> f64 {
    q(range.0 + (range.1 - range.0) * u, 0.25).clamp(range.0.min(range.1), range.0.max(range.1))
}

/// FNV-1a: a name as a hash key.
fn name_hash(s: &str) -> i64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    // Spread the last bytes' differences over every bit (names differ at their ends).
    h ^= h >> 31;
    h = h.wrapping_mul(0x7fb5_d329_728e_a185);
    h ^= h >> 27;
    h as i64
}

/// What picks a street's style: its name, else its `ref`, else its first way.
fn look_key(s: &Street, index: usize) -> String {
    if !s.name.trim().is_empty() {
        return s.name.trim().to_string();
    }
    if let Some(r) = s.tags.get("ref").filter(|r| !r.trim().is_empty()) {
        return format!("ref:{}", r.trim());
    }
    match s.ways.first() {
        Some(w) => format!("#{w}"),
        None => format!("#street{index}"),
    }
}

type GroupKey = (String, Kind, bool);

fn group_key(s: &Street, index: usize) -> GroupKey {
    (look_key(s, index), s.kind, s.link)
}

/// What the pieces of one street (one name, one kind) share, measured over all of them.
#[derive(Clone, Debug, Default)]
struct Group {
    /// `width=*`, the length-weighted median of the pieces tagged with it.
    width: Option<f64>,
    /// The carriageways' distance of the divided pieces.
    divided: Option<f64>,
    /// A sidewalk's known width.
    sidewalk: Option<f64>,
}

fn weighted_median(v: &mut Vec<(f64, f64)>) -> Option<f64> {
    v.retain(|(x, w)| x.is_finite() && w.is_finite());
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let total: f64 = v.iter().map(|(_, w)| w.max(0.01)).sum();
    let mut acc = 0.0;
    for (x, w) in v.iter() {
        acc += w.max(0.01);
        if acc >= total * 0.5 {
            return Some(*x);
        }
    }
    v.last().map(|p| p.0)
}

fn groups(net: &StreetNet, only: Option<&GroupKey>) -> BTreeMap<GroupKey, Group> {
    #[derive(Default)]
    struct Acc {
        width: Vec<(f64, f64)>,
        divided: Vec<(f64, f64)>,
        walk: Vec<(f64, f64)>,
    }
    let mut acc: BTreeMap<GroupKey, Acc> = BTreeMap::new();
    for (i, s) in net.streets.iter().enumerate() {
        if s.ring.is_some() {
            continue;
        }
        let k = group_key(s, i);
        if only.is_some_and(|o| *o != k) {
            continue;
        }
        let len = geom::length(&s.axis).max(1.0);
        let a = acc.entry(k).or_default();
        if let Some(w) = s.width.filter(|w| w.is_finite() && *w > 1.0 && *w < 60.0) {
            a.width.push((w, len));
        }
        if let Some(d) = s.divided.filter(|d| d.is_finite() && *d > 0.0) {
            a.divided.push((d, len));
        }
        for sw in s.sidewalk {
            if let Sidewalk::Yes(Some(w)) = sw {
                if w.is_finite() && w > 0.3 {
                    a.walk.push((w, len));
                }
            }
        }
    }
    acc.into_iter()
        .map(|(k, mut a)| {
            let g = Group { width: weighted_median(&mut a.width), divided: weighted_median(&mut a.divided), sidewalk: weighted_median(&mut a.walk) };
            (k, g)
        })
        .collect()
}

fn is_rural(st: &Street, kind: Kind, surface: Option<Surface>) -> bool {
    if !matches!(StyleClass::of(kind), StyleClass::Main | StyleClass::Street) || matches!(kind, Kind::LivingStreet | Kind::Busway) {
        return false;
    }
    let walk_yes = st.sidewalk.iter().any(|s| matches!(s, Sidewalk::Yes(_)));
    if walk_yes || st.lit == Some(true) {
        return false;
    }
    if surface.is_some_and(unpaved) {
        return true;
    }
    let no_walks = st.sidewalk.iter().all(|s| *s == Sidewalk::No);
    let fast = st.maxspeed.is_some_and(|v| v >= 80.0);
    fast || (no_walks && st.lit == Some(false)) || (no_walks && st.maxspeed.is_some_and(|v| v >= 60.0))
}

/// The style class a street takes its look from (see [`StyleClass`]).
pub fn class_of(st: &Street) -> StyleClass {
    if st.ring.is_some() {
        return StyleClass::Ring;
    }
    let kind = road_kind(st.kind);
    if kind == Kind::Trunk && st.tags.get("motorroad").is_some_and(|v| v == "yes") && !st.sidewalk.iter().any(|s| matches!(s, Sidewalk::Yes(_))) {
        return StyleClass::Highway;
    }
    if is_rural(st, kind, surface_of(&st.surface)) {
        return StyleClass::Rural;
    }
    StyleClass::of(kind)
}

fn road_kind(k: Kind) -> Kind {
    if k.is_road() { k } else { Kind::Service }
}

/// The style a street of a class with this look key gets.
fn choose(region: Region, class: StyleClass, key: i64, seed: u64) -> &'static Style {
    let list: Vec<&'static Style> = styles_of(region, class).collect();
    let list = if list.is_empty() { styles_of(Region::Generic, class).collect() } else { list };
    let total: f64 = list.iter().map(|s| s.weight).sum();
    let mut u = geom::hash01(key, 0x0057_171E + class as i64, seed) * total;
    for s in &list {
        if u < s.weight {
            return s;
        }
        u -= s.weight;
    }
    list.last().copied().expect("every class has a style")
}

/// The cross-section of every street (one per street, by index; a ring's street gets one too,
/// for the ring's own width): see `docs/roadnet.md`, stage C. Streets running side by side
/// closer than their bands are squeezed ([`squeeze`]).
pub fn sections(net: &StreetNet, input: &Input) -> Vec<Section> {
    sections_noted(net, input).0
}

/// [`sections`] with notes of what the squeeze could not part (streets OSM draws as one
/// corridor).
pub fn sections_noted(net: &StreetNet, input: &Input) -> (Vec<Section>, Vec<String>) {
    let g = groups(net, None);
    let mut secs: Vec<Section> = net
        .streets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let group = g.get(&group_key(s, i)).cloned().unwrap_or_default();
            make(net, i, s, &group, input.region, input.seed)
        })
        .collect();
    let notes = squeeze(net, &mut secs);
    (secs, notes)
}

// ───────────────────────────── squeeze ─────────────────────────────

/// Two streets closer than this angle (degrees) run side by side.
pub const SQUEEZE_ANGLE: f64 = 25.0;
/// Sampling step along the OSM axes (m).
const SQUEEZE_STEP: f64 = 2.0;
/// Room left between two squeezed bands (m).
const SQUEEZE_GAP: f64 = 0.5;
/// A sidewalk squeezed narrower than this is dropped (the other street's serves both).
const MIN_WALK: f64 = 1.0;

/// Where two streets run side by side: street `a`'s side `sa` faces street `b`'s side `sb`,
/// their OSM axes `d` apart at the closest (over `n` samples).
#[derive(Clone, Copy, Debug)]
struct Close {
    a: usize,
    sa: usize,
    b: usize,
    sb: usize,
    d: f64,
    n: usize,
    at: V2,
}

fn level_of(s: &Street) -> i8 {
    crate::check::level(s.layer, s.bridge, s.tunnel)
}

fn encounters(net: &StreetNet, secs: &[Section]) -> Vec<Close> {
    let n = net.streets.len().min(secs.len());
    let live = |i: usize| {
        let s = &net.streets[i];
        s.ring.is_none() && s.axis.len() >= 2 && geom::length(&s.axis) > 0.5 && s.axis.iter().all(|p| p.is_finite())
    };
    let maxhw: Vec<f64> = (0..n).map(|i| secs[i].half_width(0).max(secs[i].half_width(1))).collect();
    let mut grid = geom::Grid::new(40.0);
    let boxes: Vec<Option<geom::Bbox>> = (0..n).map(|i| live(i).then(|| geom::Bbox::of(&net.streets[i].axis).grow(maxhw[i] + 1.0))).collect();
    for (i, b) in boxes.iter().enumerate() {
        if let Some(b) = b {
            grid.insert(i, *b);
        }
    }
    let cos = SQUEEZE_ANGLE.to_radians().cos();
    let mut found: BTreeMap<(usize, usize, usize, usize), Close> = BTreeMap::new();
    for a in 0..n {
        let Some(ba) = boxes[a] else { continue };
        let sa_ = &net.streets[a];
        let la = geom::length(&sa_.axis);
        for b in grid.query(ba) {
            if b == a || boxes[b].is_none() || level_of(sa_) != level_of(&net.streets[b]) {
                continue;
            }
            let sb_ = &net.streets[b];
            let lb = geom::length(&sb_.axis);
            let reach = maxhw[a] + maxhw[b] + SQUEEZE_GAP;
            // Near a node they share the junction parts them.
            let r = maxhw[a] + maxhw[b] + 5.0;
            let shared: Vec<V2> = [sa_.from, sa_.to]
                .into_iter()
                .filter(|x| *x == sb_.from || *x == sb_.to)
                .filter_map(|x| net.nodes.get(x).map(|nd| nd.at))
                .collect();
            let steps = (la / SQUEEZE_STEP).ceil().max(1.0) as usize;
            for k in 0..=steps {
                let (p, da) = geom::point_at(&sa_.axis, la * k as f64 / steps as f64);
                if shared.iter().any(|q| (p - *q).length() < r) {
                    continue;
                }
                let (s_on_b, off) = geom::project(&sb_.axis, p);
                if off.is_nan() || off.abs() > reach || s_on_b <= 0.01 || s_on_b >= lb - 0.01 {
                    continue;
                }
                let (_, db) = geom::point_at(&sb_.axis, s_on_b);
                let dot = da.dot(db);
                if dot.abs() < cos {
                    continue;
                }
                // `a` lies on `b`'s right when off > 0: b's right side faces a.
                let sb = if off > 0.0 { 1 } else { 0 };
                let sa = if dot > 0.0 { 1 - sb } else { sb };
                let key = if a < b { (a, sa, b, sb) } else { (b, sb, a, sa) };
                let e = found.entry(key).or_insert(Close { a: key.0, sa: key.1, b: key.2, sb: key.3, d: f64::INFINITY, n: 0, at: p });
                e.n += 1;
                if off.abs() < e.d {
                    e.d = off.abs();
                    e.at = p;
                }
            }
        }
    }
    found.into_values().filter(|c| c.n >= 2).collect()
}

/// Kerb to kerb of the carriageway on one side, and the least it may be.
fn carriage(sec: &Section, side: usize, kind: Kind, divided: bool) -> (f64, f64) {
    if divided && sec.median != Median::None && sec.lanes_back > 0 {
        // (the narrower carriageway: which side it is on depends on the traffic's side)
        let per = sec.lanes_fwd.min(sec.lanes_back) as f64 * sec.lane_width + sec.sides[side].shoulder;
        (per, crate::check::min_carriageway(kind, false))
    } else {
        (sec.roadway_width() - sec.median_width, crate::check::min_carriageway(kind, sec.lanes_back > 0))
    }
}

/// Takes up to `e` from two amounts in proportion; returns what was taken.
fn take2(x: &mut f64, y: &mut f64, e: f64) -> f64 {
    let tot = *x + *y;
    if tot <= 1e-9 || e <= 0.0 {
        return 0.0;
    }
    let t = e.min(tot);
    *x -= t * *x / tot;
    *y -= t * *y / tot;
    *x = x.max(0.0);
    *y = y.max(0.0);
    t
}

/// Narrows the lanes of a section by up to `e` of half width on each side, down to `floor`
/// lane width; returns the half width taken.
fn take_lanes(sec: &mut Section, e: f64, floor: f64) -> f64 {
    let n = (sec.lanes_fwd + sec.lanes_back) as f64;
    if n <= 0.0 || e <= 0.0 || sec.lane_width <= floor {
        return 0.0;
    }
    let per = n * 0.5;
    let dl = (e / per).min(sec.lane_width - floor);
    sec.lane_width -= dl;
    dl * per
}

/// Narrows streets running side by side (within [`SQUEEZE_ANGLE`]) at one level whose bands
/// would overlap: on the facing sides, verges first, then sidewalks (the smaller street's
/// first: one sidewalk between two close roads is enough), then shoulders and lanes as far as
/// the kind's least carriageway allows, then shoulders and lanes down to the kind's least lane.
/// Streets that only meet at a common node are left to the junction. What still overlaps is
/// one corridor in OSM: noted, left as it is.
pub fn squeeze(net: &StreetNet, secs: &mut [Section]) -> Vec<String> {
    let closes = encounters(net, secs);
    let mut notes = Vec::new();
    if closes.is_empty() {
        return notes;
    }
    // Which of two streets is the bigger (keeps a shared sidewalk): rank, then width.
    let ranks: Vec<(u8, i64, std::cmp::Reverse<usize>)> =
        secs.iter().enumerate().map(|(i, sec)| (net.streets.get(i).map_or(0, |s| s.kind.rank()), (sec.roadway_width() * 100.0) as i64, std::cmp::Reverse(i))).collect();
    let rank = |i: usize| ranks[i];
    let mut squeezed = std::collections::BTreeSet::new();
    for _pass in 0..8 {
        let mut changed = false;
        for c in &closes {
            let excess = secs[c.a].half_width(c.sa) + secs[c.b].half_width(c.sb) - (c.d - SQUEEZE_GAP);
            if excess <= 1e-6 {
                continue;
            }
            changed = true;
            squeezed.insert((c.a, c.sa));
            squeezed.insert((c.b, c.sb));
            let (big, small) = if rank(c.a) >= rank(c.b) { ((c.a, c.sa), (c.b, c.sb)) } else { ((c.b, c.sb), (c.a, c.sa)) };
            let mut x = secs[c.a].clone();
            let mut y = secs[c.b].clone();
            let mut e = excess;
            // Verges.
            {
                let (mut va, mut vb) = (x.sides[c.sa].verge, y.sides[c.sb].verge);
                e -= take2(&mut va, &mut vb, e);
                x.sides[c.sa].verge = va;
                y.sides[c.sb].verge = vb;
            }
            // Sidewalks: the smaller street's first.
            for (st, side) in [small, big] {
                if e <= 0.0 {
                    break;
                }
                let sec = if st == c.a { &mut x } else { &mut y };
                let w = sec.sides[side].sidewalk;
                if w <= 0.0 {
                    continue;
                }
                let left = w - e.min(w);
                let left = if left < MIN_WALK { 0.0 } else { left };
                e -= w - left;
                sec.sides[side].sidewalk = left;
            }
            // Shoulders and lanes, keeping the least carriageway, then down to the least lane.
            let (ka, kb) = (net.streets[c.a].kind, net.streets[c.b].kind);
            let (da, db) = (net.streets[c.a].divided.is_some(), net.streets[c.b].divided.is_some());
            for keep_min in [true, false] {
                if e <= 0.0 {
                    break;
                }
                if !keep_min {
                    // Below the kind's least carriageway only when that parts them; a
                    // corridor OSM draws as one stays as wide as its kinds are.
                    let lane_room = |sec: &Section, kind: Kind| (sec.lane_width - crate::check::min_lane(kind)).max(0.0) * (sec.lanes_fwd + sec.lanes_back) as f64 * 0.5;
                    let room = x.sides[c.sa].shoulder + y.sides[c.sb].shoulder + lane_room(&x, ka) + lane_room(&y, kb);
                    if room < e {
                        break;
                    }
                }
                let slack = |sec: &Section, side: usize, kind: Kind, div: bool| {
                    let sh = sec.sides[side].shoulder;
                    if keep_min {
                        let (w, m) = carriage(sec, side, kind, div);
                        sh.min((w - m).max(0.0))
                    } else {
                        sh
                    }
                };
                let (sxa, syb) = (slack(&x, c.sa, ka, da), slack(&y, c.sb, kb, db));
                let (mut ta, mut tb) = (sxa, syb);
                let t = take2(&mut ta, &mut tb, e);
                x.sides[c.sa].shoulder -= sxa - ta;
                y.sides[c.sb].shoulder -= syb - tb;
                e -= t;
                for (sec, kind, div) in [(&mut x, ka, da), (&mut y, kb, db)] {
                    if e <= 0.0 {
                        break;
                    }
                    let least = crate::check::min_lane(kind).max(0.5);
                    let floor = if keep_min {
                        let n = (sec.lanes_fwd + sec.lanes_back) as f64;
                        let (w, m) = tighter(carriage(sec, 0, kind, div), carriage(sec, 1, kind, div));
                        let per_lane = if div && sec.median != Median::None { sec.lanes_fwd.min(sec.lanes_back) as f64 } else { n };
                        (sec.lane_width - (w - m).max(0.0) / per_lane.max(1.0)).max(least)
                    } else {
                        least
                    };
                    e -= take_lanes(sec, e, floor);
                }
            }
            secs[c.a] = x;
            secs[c.b] = y;
        }
        if !changed {
            break;
        }
    }
    let mut corridor = 0;
    for c in &closes {
        let excess = secs[c.a].kerb_offset(c.sa) + secs[c.b].kerb_offset(c.sb) - c.d;
        if excess > 0.05 {
            corridor += 1;
            let (wa, wb) = (net.streets[c.a].ways.first().copied().unwrap_or(0), net.streets[c.b].ways.first().copied().unwrap_or(0));
            notes.push(format!(
                "section: streets {} (way {wa}) and {} (way {wb}) run as one corridor at ({:.0}, {:.0}): roadways overlap by {excess:.1} m, left to the topology",
                c.a, c.b, c.at.x, c.at.y
            ));
        }
    }
    notes.push(format!("section: squeezed {} sides of streets running side by side ({} pairs, {corridor} corridors)", squeezed.len(), closes.len()));
    notes
}

/// Of two (width, least width), the one with less to spare.
fn tighter(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    if a.0 - a.1 <= b.0 - b.1 { a } else { b }
}

/// One street's cross-section.
pub fn section_for(net: &StreetNet, index: usize, street: &Street, region: Region, seed: u64) -> Section {
    let k = group_key(street, index);
    let group = groups(net, Some(&k)).remove(&k).unwrap_or_default();
    make(net, index, street, &group, region, seed)
}

fn sane_lanes(l: Option<(u8, u8)>, oneway: bool, kind: Kind) -> Option<(u8, u8)> {
    let (f, b) = l?;
    let cap = max_lanes(kind).max(1) + 2;
    let (f, b) = (f.min(cap), b.min(cap));
    if f == 0 && b == 0 {
        return None;
    }
    if oneway {
        return Some((f.max(b), 0));
    }
    if f == 0 || b == 0 {
        // Only a total known: split it.
        let t = f.max(b).max(2);
        return Some((t.div_ceil(2), t / 2));
    }
    Some((f, b))
}

fn make(net: &StreetNet, index: usize, st: &Street, g: &Group, region: Region, seed: u64) -> Section {
    if let Some(r) = st.ring.and_then(|i| net.rings.get(i)) {
        return ring_section(st, r, region, seed, index);
    }
    let kind = road_kind(st.kind);
    let key = name_hash(&look_key(st, index));
    let tag_surface = surface_of(&st.surface);
    let class = class_of(st);
    let style = choose(region, class, key, seed);
    let u = |salt: i64| geom::hash01(key, salt, seed);
    let main = matches!(class, StyleClass::Main | StyleClass::Highway) || (class == StyleClass::Rural && kind.class() == 0);
    let fast_link = st.link && matches!(kind, Kind::Motorway | Kind::Trunk);

    // Lanes.
    let divided = st.divided.is_some() && !st.oneway;
    let oneway = st.oneway;
    let usual = usual_lanes(kind, region, divided, st.link);
    let cap = (if main { usual + 1 } else { usual }).min(max_lanes(kind)).max(1);
    let (lo, hi) = lane_range(kind, region);
    let mut lw = q(lo + (hi - lo) * style.lane, 0.05);
    if st.link || st.maxspeed.is_some_and(|v| v >= 70.0) || class == StyleClass::Highway {
        lw = hi;
    }
    let gutter = if st.link { style.gutter.min(1.0) } else { style.gutter };
    let tagged = sane_lanes(st.lanes, oneway, kind);
    let width = g.width.or(st.width).filter(|w| *w > 2.0);
    let (f, b) = match (tagged, width) {
        (Some(l), _) => l,
        (None, Some(w)) => {
            // As many lanes of the kind's narrowest width as fit (what is left over is
            // shoulder or parking).
            let room = w - 2.0 * gutter + 0.1;
            if oneway || divided {
                let n = ((room / lo).floor().max(1.0) as u8).clamp(1, cap);
                if oneway { (n, 0) } else { (n, n) }
            } else {
                let n = ((room / (2.0 * lo)).floor().max(1.0) as u8).clamp(1, cap);
                (n, n)
            }
        }
        (None, None) => {
            if oneway {
                let one = if main && !st.link { usual.max(1) } else { 1 };
                (one, 0)
            } else {
                (usual, usual)
            }
        }
    };
    let (mut f, mut b) = if oneway { (f.max(1), 0) } else { (f.max(1), b.max(1)) };
    // A divided road whose carriageways OSM drew closer than its usual lanes fit (with a
    // 1 m median): fewer lanes, when the lanes are not tagged.
    if divided && tagged.is_none() {
        let d = g.divided.or(st.divided).unwrap_or(0.0);
        while f.max(b) > 1 && d - (f + b) as f64 * lw * 0.5 < 1.0 {
            f = f.saturating_sub(1).max(1);
            b = b.saturating_sub(1).max(1);
        }
    }

    // A painted median (a turning lane) on a wide undivided road, when the style has one.
    let mut painted = if !divided && b > 0 && f >= 2 && b >= 2 { style.undivided_median } else { 0.0 };

    // Shoulders: gutter, parking, or what a `width` tag leaves over.
    let mut sh = [gutter, gutter];
    // Parking strips: not on links, divided or fast roads, busways or motorway-like roads; a
    // one-way street parks on one side only.
    let parking_ok = !st.link && !divided && kind != Kind::Busway && class != StyleClass::Highway && !st.maxspeed.is_some_and(|v| v >= 70.0);
    if let Some(w) = width {
        // Per carriageway when divided.
        let lanes_here = if divided { f.max(b) } else { f + b } as f64;
        let mut room = w - 2.0 * gutter;
        if painted > 0.0 && room - painted < lanes_here * lo {
            painted = 0.0;
        }
        room -= painted;
        lw = q((room / lanes_here).clamp(lo, hi + 0.25), 0.05);
        let rest = (room - lanes_here * lw).max(0.0);
        let extra = if divided { rest.min(2.5) } else { (rest * 0.5).min(2.5) };
        sh = [gutter + extra, gutter + extra];
    } else if parking_ok && style.parking > 0.0 {
        match style.parking_sides {
            0 => {}
            1 => {
                let i = if u(31) < 0.5 { 0 } else { 1 };
                sh[i] += style.parking;
            }
            _ if oneway => {
                let i = if u(31) < 0.5 { 0 } else { 1 };
                sh[i] += style.parking;
            }
            _ => {
                sh[0] += style.parking;
                sh[1] += style.parking;
            }
        }
    }

    // A one-way motorway carriageway: the hard shoulder on the outside, a narrow one by the
    // central reservation (on the left; on the right where traffic keeps left).
    if class == StyleClass::Highway && oneway && !divided {
        let inner = if region == Region::British { 1 } else { 0 };
        sh[inner] = sh[inner].min(1.0);
    }

    // Never narrower than a real road of the kind.
    let (min2, min1) = min_roadway(kind);
    if divided {
        let per = f.min(b) as f64 * lw + sh[0].min(sh[1]);
        let need = min1 - 0.5 - per;
        if need > 0.0 {
            sh[0] += need;
            sh[1] += need;
        }
    } else {
        let min = if b == 0 { min1 } else { min2 };
        let road = (f + b) as f64 * lw + sh[0] + sh[1];
        if road < min {
            let add = (min - road) * 0.5;
            sh[0] += add;
            sh[1] += add;
        }
    }
    sh = [(sh[0] / 0.05 - 1e-6).ceil() * 0.05 + 0.0, (sh[1] / 0.05 - 1e-6).ceil() * 0.05 + 0.0];

    // Median.
    let (median, median_width) = if divided {
        let d = g.divided.or(st.divided).unwrap_or(0.0);
        median_for(style, d - (f + b) as f64 * lw * 0.5)
    } else if painted > 0.0 {
        (Median::Painted, painted)
    } else {
        (Median::None, 0.0)
    };

    // Surface.
    let mut surface = tag_surface.unwrap_or(style.surface);
    if tag_surface.is_none() && kind == Kind::LivingStreet && region == Region::CentralEurope {
        surface = Surface::PavingStones;
    }

    // Sides.
    let kerb = if unpaved(surface) || matches!(class, StyleClass::Rural | StyleClass::Track | StyleClass::Highway) { 0.0 } else { style.kerb };
    let verge = pick(style.verge, u(41));
    let walk_w = |u: f64| {
        if style.sidewalk.1 > 0.0 {
            pick(style.sidewalk, u)
        } else {
            match kind.class() {
                0 => 3.0,
                1 => 2.0,
                _ => 1.5,
            }
        }
    };
    let style_walk = pick(style.sidewalk, u(42));
    let one_side = if u(43) < 0.5 { 0 } else { 1 };
    // Motorways, trunk roads and slip roads have no sidewalks or verges unless OSM maps a
    // sidewalk; busways (often running beside a road) keep only a narrow one.
    let bare = st.link || matches!(kind, Kind::Motorway | Kind::Trunk) || class == StyleClass::Highway;
    let no_walk_service = kind == Kind::Service && st.tags.get("service").is_some_and(|v| matches!(v.as_str(), "parking_aisle" | "driveway" | "drive-through" | "emergency_access"));
    let mut sides = [Side::default(); 2];
    for (i, side) in sides.iter_mut().enumerate() {
        let by_style = match style.sidewalk_sides {
            0 => false,
            1 => i == one_side,
            _ => true,
        } && !fast_link;
        let sidewalk = match st.sidewalk[i] {
            Sidewalk::No => 0.0,
            // (an aisle of a car park, a drive to one house: no sidewalk unless mapped)
            Sidewalk::Unknown if no_walk_service => 0.0,
            Sidewalk::Yes(Some(w)) if w.is_finite() && w > 0.3 => g.sidewalk.unwrap_or(w).clamp(1.0, 6.0),
            Sidewalk::Yes(_) => walk_w(u(42)),
            Sidewalk::Unknown => {
                if by_style {
                    style_walk
                } else {
                    0.0
                }
            }
        };
        let tagged_walk = matches!(st.sidewalk[i], Sidewalk::Yes(_));
        let mut sidewalk = q(sidewalk, 0.05);
        let mut verge = verge;
        if bare {
            if !tagged_walk {
                sidewalk = 0.0;
            }
            verge = if sidewalk > 0.0 { verge.min(1.0) } else { 0.0 };
        }
        if kind == Kind::Busway {
            verge = 0.0;
            if !tagged_walk {
                sidewalk = sidewalk.min(2.0);
            }
        }
        // Everything outside the kerb at most ~6 m (more only for a wider mapped sidewalk).
        let cap = OUTSIDE_CAP.max(sidewalk);
        verge = verge.min((cap - sidewalk).max(0.0));
        *side = Side {
            shoulder: sh[i],
            kerb,
            verge,
            verge_surface: style.verge_surface,
            sidewalk,
            sidewalk_surface: style.sidewalk_surface,
        };
    }

    // Markings.
    let marked_surface = matches!(surface, Surface::Asphalt | Surface::AsphaltWorn | Surface::Concrete);
    let no_marks = !marked_surface
        || matches!(class, StyleClass::Service | StyleClass::Track)
        || kind == Kind::LivingStreet
        || st.tags.get("lane_markings").is_some_and(|v| v == "no");
    let markings = if no_marks {
        Markings::default()
    } else {
        let wide = f >= 2 || b >= 2;
        let mut centre = if b == 0 || divided || median == Median::Painted { Line::None } else if wide { style.centre_wide } else { style.centre };
        if centre == Line::None && b > 0 && !divided && median == Median::None && (main || matches!(kind, Kind::Tertiary | Kind::Busway)) {
            centre = if wide { Line::Double } else { Line::Dashed };
        }
        Markings {
            centre,
            lanes: if wide { style.lane_lines } else { Line::None },
            edges: if main || class == StyleClass::Rural { style.edges } else { Line::None },
            yellow_centre: style.yellow_centre && centre != Line::None,
        }
    };

    Section { lanes_fwd: f, lanes_back: b, lane_width: lw, median, median_width, sides, surface, markings, style: style.name.to_string() }
}

/// A roundabout's ring road: one-way, one lane (4.5 m) on rings under 20 m radius, two
/// (4.0 m each) on bigger ones unless OSM says how many; no centre line; kerbs both sides; a
/// sidewalk round the outside only (the island side has none).
fn ring_section(st: &Street, r: &Ring, region: Region, seed: u64, index: usize) -> Section {
    let key = name_hash(&format!("ring:{}", r.ways.first().copied().unwrap_or(index as i64)));
    let style = choose(region, StyleClass::Ring, key, seed);
    let u = |salt: i64| geom::hash01(key, salt, seed);
    let radius = if r.radius.is_finite() { r.radius } else { 15.0 };
    let mut lanes = if r.lanes > 0 { r.lanes.min(3) } else if radius >= 20.0 { 2 } else { 1 };
    if radius < 12.0 {
        lanes = 1;
    }
    let lw = if radius < 20.0 { 4.5 } else { 4.0 };
    // Which side the island is on: the centre to the left of the way round (anticlockwise) → 0.
    let mut turn = 0.0;
    for w in st.axis.windows(2) {
        let a = w[0] - r.centre;
        let d = w[1] - w[0];
        turn += a.x * d.y - a.y * d.x;
    }
    let island = if turn >= 0.0 { 0 } else { 1 };
    let surface = surface_of(&st.surface).unwrap_or(style.surface);
    let kerb = if unpaved(surface) { 0.0 } else { style.kerb };
    let mut sides = [Side { kerb, verge_surface: style.verge_surface, sidewalk_surface: style.sidewalk_surface, ..Side::default() }; 2];
    let outer = 1 - island;
    sides[outer].verge = pick(style.verge, u(41));
    sides[outer].sidewalk = match st.sidewalk[outer] {
        Sidewalk::No => 0.0,
        Sidewalk::Yes(Some(w)) if w.is_finite() && w > 0.3 => q(w.clamp(1.0, 6.0), 0.05),
        _ => pick(style.sidewalk, u(42)),
    };
    let marked = matches!(surface, Surface::Asphalt | Surface::AsphaltWorn | Surface::Concrete);
    let markings = Markings { lanes: if lanes >= 2 && marked { Line::Dashed } else { Line::None }, ..Markings::default() };
    Section { lanes_fwd: lanes, lanes_back: 0, lane_width: lw, median: Median::None, median_width: 0.0, sides, surface, markings, style: style.name.to_string() }
}
