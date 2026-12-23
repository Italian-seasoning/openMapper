//! What the designer reads: OpenStreetMap's ways and tagged points, already in world metres.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::geom::{Bbox, V2};

pub type Tags = BTreeMap<String, String>;

/// An OSM way: its node ids and their positions (world metres), one for one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Way {
    pub id: i64,
    pub nodes: Vec<i64>,
    pub pts: Vec<V2>,
    pub tags: Tags,
}

impl Way {
    pub fn tag(&self, k: &str) -> &str {
        self.tags.get(k).map(|s| s.as_str()).unwrap_or("")
    }
}

/// A tagged OSM node (a crossing, traffic signals, a lamp, a bench, a tree...).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Point {
    pub id: i64,
    pub at: V2,
    pub tags: Tags,
}

impl Point {
    pub fn tag(&self, k: &str) -> &str {
        self.tags.get(k).map(|s| s.as_str()).unwrap_or("")
    }
}

/// Where in the world the map is: picks the look of the roads (cross-sections, markings,
/// kerbs) that are usual there.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Region {
    /// Russia, Belarus, Ukraine, Kazakhstan...: wide avenues, high kerbs, yards' drives.
    PostSoviet,
    /// Germany, Austria, Switzerland, the Netherlands, Poland, Czechia...
    CentralEurope,
    /// France, Spain, Italy...: roundabouts everywhere.
    SouthernEurope,
    /// The UK and Ireland (usually with `left_hand`).
    British,
    /// The USA and Canada: wide lanes, yellow centre lines.
    NorthAmerica,
    #[default]
    Generic,
}

impl Region {
    /// The region of a place on the Earth (a rough guess from latitude and longitude).
    pub fn at(lat: f64, lon: f64) -> Region {
        if (24.0..72.0).contains(&lat) && (-170.0..-50.0).contains(&lon) {
            return Region::NorthAmerica;
        }
        if (49.8..61.0).contains(&lat) && (-11.0..2.0).contains(&lon) {
            return Region::British;
        }
        if (36.0..46.5).contains(&lat) && (-10.0..19.0).contains(&lon) {
            return Region::SouthernEurope;
        }
        if (45.5..56.0).contains(&lat) && (2.0..24.0).contains(&lon) {
            return Region::CentralEurope;
        }
        if (40.0..75.0).contains(&lat) && (23.0..180.0).contains(&lon) {
            return Region::PostSoviet;
        }
        Region::Generic
    }
}

/// Everything the designer is given.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Input {
    pub ways: Vec<Way>,
    pub points: Vec<Point>,
    /// The area that is made (world metres): what runs out of it is cut at its edge.
    pub clip: Bbox,
    pub left_hand: bool,
    pub region: Region,
    /// The randomness of the choices (styles, spacing), so a run can be made again exactly.
    pub seed: u64,
}

impl Input {
    pub fn inside(&self, p: V2) -> bool {
        self.clip.contains(p)
    }
}
