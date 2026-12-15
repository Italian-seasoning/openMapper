//! Which coordinate system a cloud is in, from its GeoTIFF keys or its well-known text: the
//! UTM zones (WGS84, ETRS89, NAD83) are what the import can place by itself; anything else
//! is put where the view is.

use glam::DVec2;

use super::utm;

/// A coordinate system the import knows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Crs {
    /// Not said, or not read.
    Unknown,
    /// A UTM zone; `prefixed`: the easting has the zone number in front of it (EPSG 4647,
    /// 5650: 32 500 000 for 500 000 in zone 32).
    Utm { zone: u8, north: bool, prefixed: bool },
    /// Latitude and longitude in degrees (x the longitude).
    Geographic,
    /// An EPSG code the import cannot turn into latitude and longitude.
    Other(u32),
}

impl Crs {
    /// Latitude and longitude of a point in this system, if it can say.
    pub fn lat_lon(&self, p: DVec2) -> Option<(f64, f64)> {
        match *self {
            Crs::Utm { zone, north, prefixed } => {
                let e = if prefixed { p.x - zone as f64 * 1_000_000.0 } else { p.x };
                Some(utm::inverse(e, p.y, zone, north))
            }
            Crs::Geographic => Some((p.y, p.x)),
            _ => None,
        }
    }

    /// Metres on the ground in this system (not degrees).
    pub fn metric(&self) -> bool {
        !matches!(self, Crs::Geographic)
    }

    pub fn describe(&self) -> String {
        match *self {
            Crs::Unknown => crate::i18n::tr("not given", "не указана").to_string(),
            Crs::Utm { zone, north, .. } => format!("UTM {zone}{}", if north { "N" } else { "S" }),
            Crs::Geographic => crate::i18n::tr("latitude / longitude", "широта / долгота").to_string(),
            Crs::Other(c) => format!("EPSG:{c} ({})", crate::i18n::tr("not supported: placed at the view", "не поддерживается: ставится в центр вида")),
        }
    }
}

/// The system an EPSG code names.
pub fn of_epsg(code: u32) -> Crs {
    match code {
        32601..=32660 => Crs::Utm { zone: (code - 32600) as u8, north: true, prefixed: false },
        32701..=32760 => Crs::Utm { zone: (code - 32700) as u8, north: false, prefixed: false },
        // ETRS89 / UTM zones 28N to 38N
        25828..=25838 => Crs::Utm { zone: (code - 25800) as u8, north: true, prefixed: false },
        // NAD83 / UTM zones 1N to 23N
        26901..=26923 => Crs::Utm { zone: (code - 26900) as u8, north: true, prefixed: false },
        // ETRS89 / UTM with the zone in front of the easting (German states)
        5649 => Crs::Utm { zone: 31, north: true, prefixed: true },
        4647 => Crs::Utm { zone: 32, north: true, prefixed: true },
        5650 => Crs::Utm { zone: 33, north: true, prefixed: true },
        4326 | 4258 | 4269 | 4979 | 4937 | 4617 => Crs::Geographic,
        0 => Crs::Unknown,
        c => Crs::Other(c),
    }
}

/// "UTM zone 32N" (or "UTM32N", "UTM 33 S") in a name.
pub fn of_name(text: &str) -> Option<Crs> {
    let up = text.to_ascii_uppercase();
    let mut from = 0;
    while let Some(i) = up[from..].find("UTM") {
        let rest = up[from + i + 3..].trim_start_matches([' ', '_', '-']);
        let rest = rest.strip_prefix("ZONE").unwrap_or(rest).trim_start_matches([' ', '_', '-']);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(zone) = digits.parse::<u8>() && (1..=60).contains(&zone) {
            let after = rest[digits.len()..].trim_start();
            let north = !after.starts_with('S');
            return Some(Crs::Utm { zone, north, prefixed: false });
        }
        from += i + 3;
    }
    None
}

/// The system well-known text (WKT 1 or 2) describes: the first EPSG code in it that is a UTM
/// zone, else one named "UTM zone", else latitude and longitude when it is not projected.
pub fn of_wkt(wkt: &str) -> Crs {
    let codes = epsg_codes(wkt);
    if let Some(c) = codes.iter().map(|c| of_epsg(*c)).find(|c| matches!(c, Crs::Utm { .. })) {
        return c;
    }
    if let Some(c) = of_name(wkt) {
        return c;
    }
    let up = wkt.trim_start().to_ascii_uppercase();
    let projected = up.contains("PROJCS") || up.contains("PROJCRS") || up.contains("PROJECTION");
    if !projected && (up.starts_with("GEOGCS") || up.starts_with("GEOGCRS") || up.starts_with("GEODCRS")) {
        return Crs::Geographic;
    }
    // (a projected system's own code is the last one at its level: after its GEOGCS)
    codes.last().map(|c| of_epsg(*c)).unwrap_or(Crs::Unknown)
}

/// Every `AUTHORITY["EPSG","n"]` / `ID["EPSG",n]` code, in order.
fn epsg_codes(wkt: &str) -> Vec<u32> {
    let up = wkt.to_ascii_uppercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = up[from..].find("\"EPSG\"") {
        let rest = &up[from + i + 6..];
        let num: String = rest.trim_start_matches([',', ' ', '"']).chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = num.parse() {
            out.push(n);
        }
        from += i + 6;
    }
    out
}

/// The system a GeoTIFF key directory (and its ASCII parameters) names, with the EPSG code.
pub fn of_geokeys(keys: &[u16], ascii: Option<&str>) -> (Crs, Option<u32>) {
    if keys.len() < 4 {
        return (Crs::Unknown, None);
    }
    let n = keys[3] as usize;
    let (mut model, mut projected, mut geographic) = (0u16, 0u16, 0u16);
    for e in keys[4..].chunks_exact(4).take(n) {
        // (a value of the key itself: location 0)
        if e[1] != 0 {
            continue;
        }
        match e[0] {
            1024 => model = e[3],
            3072 => projected = e[3],
            2048 => geographic = e[3],
            _ => {}
        }
    }
    if projected != 0 && projected != 32767 {
        return (of_epsg(projected as u32), Some(projected as u32));
    }
    if let Some(c) = ascii.and_then(of_name) {
        return (c, None);
    }
    if model == 2 || (projected == 0 && geographic != 0 && model != 1) {
        return (Crs::Geographic, (geographic != 0).then_some(geographic as u32));
    }
    (Crs::Unknown, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lidar_crs_from_codes_names_and_wkt() {
        assert_eq!(of_epsg(25832), Crs::Utm { zone: 32, north: true, prefixed: false });
        assert_eq!(of_epsg(32733), Crs::Utm { zone: 33, north: false, prefixed: false });
        assert_eq!(of_epsg(31468), Crs::Other(31468));
        assert_eq!(of_name("ETRS89 / UTM zone 33N"), Some(Crs::Utm { zone: 33, north: true, prefixed: false }));
        assert_eq!(of_name("WGS 84 / UTM zone 56S"), Some(Crs::Utm { zone: 56, north: false, prefixed: false }));
        let wkt = r#"COMPD_CS["ETRS89 / UTM zone 32N + DHHN2016 height",PROJCS["ETRS89 / UTM zone 32N",GEOGCS["ETRS89",DATUM["European_Terrestrial_Reference_System_1989",SPHEROID["GRS 1980",6378137,298.257222101,AUTHORITY["EPSG","7019"]],AUTHORITY["EPSG","6258"]],AUTHORITY["EPSG","4258"]],PROJECTION["Transverse_Mercator"],UNIT["metre",1,AUTHORITY["EPSG","9001"]],AUTHORITY["EPSG","25832"]],VERT_CS["DHHN2016 height",AUTHORITY["EPSG","7837"]]]"#;
        assert_eq!(of_wkt(wkt), Crs::Utm { zone: 32, north: true, prefixed: false });
        let gk = r#"PROJCS["DHDN / 3-degree Gauss-Kruger zone 4",GEOGCS["DHDN",AUTHORITY["EPSG","4314"]],PROJECTION["Transverse_Mercator"],AUTHORITY["EPSG","31468"]]"#;
        assert_eq!(of_wkt(gk), Crs::Other(31468));
        assert_eq!(of_wkt(r#"GEOGCS["WGS 84",AUTHORITY["EPSG","4326"]]"#), Crs::Geographic);
        let keys = [1, 1, 0, 2, 1024, 0, 1, 1, 3072, 0, 1, 32633];
        assert_eq!(of_geokeys(&keys, None), (Crs::Utm { zone: 33, north: true, prefixed: false }, Some(32633)));
    }

    #[test]
    fn lidar_crs_prefixed_easting() {
        let c = of_epsg(4647);
        let (lat, lon) = c.lat_lon(DVec2::new(32_500_000.0, 5_000_000.0)).unwrap();
        assert!((lon - 9.0).abs() < 1e-9 && lat > 45.0 && lat < 45.2);
    }
}
