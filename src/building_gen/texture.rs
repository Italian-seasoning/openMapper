//! The kinds of facade and roof of the made buildings: their usual colours and window bays
//! (the walls' proportions). The buildings are made without drawn textures: their own plain
//! texture holds flat colours until someone paints one.


/// The kind of facade.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Facade {
    House,
    Apartments,
    Commercial,
    Industrial,
    Public,
    Garage,
    Church,
}

impl Facade {

    /// How wide one window bay is (metres): the facade picture's width, half the ground
    /// floor's.
    pub fn bay(self) -> f64 {
        match self {
            Facade::House => 3.0,
            Facade::Apartments => 3.2,
            Facade::Commercial => 4.0,
            Facade::Industrial => 6.0,
            Facade::Public => 3.6,
            Facade::Garage => 3.0,
            Facade::Church => 4.5,
        }
    }

    /// The colours walls of this kind are, where OSM does not say.
    pub fn palette(self) -> &'static [[u8; 3]] {
        match self {
            Facade::House => &[[226, 214, 190], [238, 232, 218], [214, 190, 160], [200, 170, 140], [232, 220, 170]],
            Facade::Apartments => &[[222, 216, 204], [205, 196, 180], [232, 214, 180], [190, 186, 180], [214, 190, 170]],
            Facade::Commercial => &[[210, 210, 206], [190, 196, 200], [226, 220, 210], [176, 170, 164]],
            Facade::Industrial => &[[170, 174, 176], [150, 158, 166], [190, 186, 176], [140, 120, 100]],
            Facade::Public => &[[226, 218, 196], [214, 200, 176], [200, 204, 206]],
            Facade::Garage => &[[180, 178, 172], [160, 156, 150], [196, 188, 172]],
            Facade::Church => &[[232, 226, 212], [214, 206, 190], [180, 150, 120]],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum RoofLook {
    Tiles,
    Metal,
    Gravel,
}

impl RoofLook {

    /// From OSM's `roof:material`.
    pub fn from_osm(s: &str) -> Option<RoofLook> {
        Some(match s.trim() {
            "roof_tiles" | "tiles" | "tile" | "slate" | "stone" | "thatch" | "wood" => RoofLook::Tiles,
            "metal" | "metal_sheet" | "copper" | "tin" | "zinc" | "aluminium" | "steel" | "glass" => RoofLook::Metal,
            "gravel" | "concrete" | "asphalt" | "tar_paper" | "plants" | "grass" | "pebblestone" | "eternit" => RoofLook::Gravel,
            _ => return None,
        })
    }

    /// How many metres of roof one picture covers.
    pub fn size(self) -> f64 {
        match self {
            RoofLook::Tiles => 3.0,
            RoofLook::Metal => 4.0,
            RoofLook::Gravel => 6.0,
        }
    }

    pub fn palette(self) -> &'static [[u8; 3]] {
        match self {
            RoofLook::Tiles => &[[150, 70, 50], [120, 60, 45], [90, 80, 78], [165, 90, 60]],
            RoofLook::Metal => &[[120, 124, 128], [90, 100, 96], [70, 74, 80], [110, 60, 50]],
            RoofLook::Gravel => &[[128, 126, 122], [110, 108, 104], [140, 136, 128]],
        }
    }
}

/// How many metres of concrete one picture covers.
pub const CONCRETE_SIZE: f64 = 2.0;

