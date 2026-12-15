//! Transverse Mercator on the WGS84 ellipsoid (UTM, and the ETRS89 / NAD83 zones, whose GRS80
//! ellipsoid differs from WGS84 by a tenth of a millimetre): Krüger's series to the fourth
//! order, good to a few millimetres anywhere within a zone.

// (the forward way is what the tests check the inverse against)
#![cfg_attr(not(test), allow(dead_code))]

const A: f64 = 6_378_137.0;
const F: f64 = 1.0 / 298.257_223_563;
/// UTM's scale on the central meridian.
const K0: f64 = 0.9996;
const FALSE_EASTING: f64 = 500_000.0;
const FALSE_NORTHING_SOUTH: f64 = 10_000_000.0;

/// The series' constants, all from the third flattening n.
struct Series {
    /// The rectifying radius (the meridian's length over 2π).
    a: f64,
    alpha: [f64; 4],
    beta: [f64; 4],
    delta: [f64; 4],
    /// The eccentricity.
    e: f64,
}

fn series() -> Series {
    let n = F / (2.0 - F);
    let (n2, n3, n4) = (n * n, n * n * n, n * n * n * n);
    Series {
        a: A / (1.0 + n) * (1.0 + n2 / 4.0 + n4 / 64.0),
        alpha: [
            n / 2.0 - 2.0 * n2 / 3.0 + 5.0 * n3 / 16.0 + 41.0 * n4 / 180.0,
            13.0 * n2 / 48.0 - 3.0 * n3 / 5.0 + 557.0 * n4 / 1440.0,
            61.0 * n3 / 240.0 - 103.0 * n4 / 140.0,
            49561.0 * n4 / 161280.0,
        ],
        beta: [
            n / 2.0 - 2.0 * n2 / 3.0 + 37.0 * n3 / 96.0 - n4 / 360.0,
            n2 / 48.0 + n3 / 15.0 - 437.0 * n4 / 1440.0,
            17.0 * n3 / 480.0 - 37.0 * n4 / 840.0,
            4397.0 * n4 / 161280.0,
        ],
        delta: [
            2.0 * n - 2.0 * n2 / 3.0 - 2.0 * n3 + 116.0 * n4 / 45.0,
            7.0 * n2 / 3.0 - 8.0 * n3 / 5.0 - 227.0 * n4 / 45.0,
            56.0 * n3 / 15.0 - 136.0 * n4 / 35.0,
            4279.0 * n4 / 630.0,
        ],
        e: (F * (2.0 - F)).sqrt(),
    }
}

/// The central meridian of a UTM zone (degrees).
pub fn central_meridian(zone: u8) -> f64 {
    zone as f64 * 6.0 - 183.0
}

/// The UTM zone a longitude lies in (Norway's and Svalbard's exceptions left out).
pub fn zone_of(lon: f64) -> u8 {
    (((lon + 180.0) / 6.0).floor() as i32 + 1).clamp(1, 60) as u8
}

/// Easting and northing (m) of a latitude and longitude (degrees) in UTM zone `zone`,
/// north or south of the equator.
pub fn forward(lat: f64, lon: f64, zone: u8, north: bool) -> (f64, f64) {
    let s = series();
    let phi = lat.to_radians();
    let lam = (lon - central_meridian(zone)).to_radians();
    let t = (phi.sin().atanh() - s.e * (s.e * phi.sin()).atanh()).sinh();
    let xi_p = t.atan2(lam.cos());
    let eta_p = (lam.sin() / (1.0 + t * t).sqrt()).atanh();
    let (mut xi, mut eta) = (xi_p, eta_p);
    for (j, a) in s.alpha.iter().enumerate() {
        let k = 2.0 * (j + 1) as f64;
        xi += a * (k * xi_p).sin() * (k * eta_p).cosh();
        eta += a * (k * xi_p).cos() * (k * eta_p).sinh();
    }
    let e = FALSE_EASTING + K0 * s.a * eta;
    let n = K0 * s.a * xi + if north { 0.0 } else { FALSE_NORTHING_SOUTH };
    (e, n)
}

/// Latitude and longitude (degrees) of an easting and northing in UTM zone `zone`.
pub fn inverse(e: f64, n: f64, zone: u8, north: bool) -> (f64, f64) {
    let s = series();
    let xi = (n - if north { 0.0 } else { FALSE_NORTHING_SOUTH }) / (K0 * s.a);
    let eta = (e - FALSE_EASTING) / (K0 * s.a);
    let (mut xi_p, mut eta_p) = (xi, eta);
    for (j, b) in s.beta.iter().enumerate() {
        let k = 2.0 * (j + 1) as f64;
        xi_p -= b * (k * xi).sin() * (k * eta).cosh();
        eta_p -= b * (k * xi).cos() * (k * eta).sinh();
    }
    let chi = (xi_p.sin() / eta_p.cosh()).asin();
    let mut phi = chi;
    for (j, d) in s.delta.iter().enumerate() {
        phi += d * (2.0 * (j + 1) as f64 * chi).sin();
    }
    let lam = eta_p.sinh().atan2(xi_p.cos());
    (phi.to_degrees(), central_meridian(zone) + lam.to_degrees())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lidar_utm_central_meridian_northing_is_the_scaled_meridian_arc() {
        // the meridian arc from the equator to 45° on WGS84 is 4 984 944.378 m
        let (e, n) = forward(45.0, 9.0, 32, true);
        assert!((e - 500_000.0).abs() < 1e-6, "{e}");
        assert!((n - 4_984_944.378 * K0).abs() < 0.01, "{n}");
        let (e, n) = forward(0.0, 15.0, 33, true);
        assert!((e - 500_000.0).abs() < 1e-6 && n.abs() < 1e-6);
    }

    /// (lat, lon, zone, easting, northing): the Brandenburg Gate in Berlin, Munich, Cape Town
    /// and Helsinki, as Snyder's series (USGS) gives them.
    const KNOWN: &[(f64, f64, u8, f64, f64)] = &[
        (52.516_275, 13.377_704, 33, 389_918.042, 5_819_699.133),
        (48.137, 11.575, 32, 691_567.326, 5_334_734.331),
        (-33.92, 18.42, 34, 261_488.826, 6_243_716.333),
        (60.17, 24.94, 35, 385_700.421, 6_672_126.744),
    ];

    #[test]
    fn lidar_utm_known_points() {
        for &(lat, lon, zone, e0, n0) in KNOWN {
            let (e, n) = forward(lat, lon, zone, lat >= 0.0);
            assert!((e - e0).abs() < 0.1 && (n - n0).abs() < 0.1, "{lat} {lon}: {e} {n}, wanted {e0} {n0}");
        }
    }

    #[test]
    fn lidar_utm_round_trip() {
        for &(lat, lon) in &[(52.52, 13.40), (48.137, 11.575), (-33.92, 18.42), (60.17, 24.94), (1.0, 2.5)] {
            let z = zone_of(lon);
            let north = lat >= 0.0;
            let (e, n) = forward(lat, lon, z, north);
            let (la, lo) = inverse(e, n, z, north);
            assert!((la - lat).abs() < 1e-8 && (lo - lon).abs() < 1e-8, "{lat} {lon} came back as {la} {lo}");
        }
    }
}
