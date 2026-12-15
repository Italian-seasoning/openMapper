//! The files a cloud comes in: LAS and LAZ, plain text (x y z [intensity] [class]) and
//! elevation rasters (GeoTIFF), each read as a stream of points.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context};
use glam::DVec2;

use super::crs::{self, Crs};
use super::{las, Point};

/// What kind of file it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Las,
    Laz,
    Text,
    Raster,
}

impl Format {
    pub fn of(path: &Path) -> Option<Format> {
        match path.extension()?.to_string_lossy().to_ascii_lowercase().as_str() {
            "las" => Some(Format::Las),
            "laz" => Some(Format::Laz),
            "xyz" | "txt" | "csv" | "pts" => Some(Format::Text),
            "tif" | "tiff" => Some(Format::Raster),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Las => "LAS",
            Format::Laz => "LAZ",
            Format::Text => "XYZ",
            Format::Raster => "GeoTIFF",
        }
    }
}

/// The extensions the file dialog offers.
pub const EXTENSIONS: &[&str] = &["las", "laz", "xyz", "txt", "csv", "pts", "tif", "tiff"];

/// What one file holds, as far as a quick look tells.
#[derive(Debug, Clone)]
pub struct Info {
    pub path: PathBuf,
    pub format: Format,
    pub points: u64,
    pub min: [f64; 3],
    pub max: [f64; 3],
    pub crs: Crs,
    pub epsg: Option<u32>,
    /// How many points of each class were seen (of the first ones read).
    pub classes: Vec<(u8, u64)>,
    /// A raster's cell (its pixel's size on the ground, in its own units).
    pub cell: Option<f64>,
}

impl Info {
    /// Ground points (class 2) were seen: the cloud is classified.
    pub fn classified(&self) -> bool {
        self.classes.iter().any(|(c, n)| *c == 2 && *n > 0)
    }

    /// Points per square metre (or per square unit).
    pub fn density(&self) -> f64 {
        let area = (self.max[0] - self.min[0]) * (self.max[1] - self.min[1]);
        if area > 0.0 { self.points as f64 / area } else { 0.0 }
    }
}

/// How many points are read to see the classes.
const SAMPLE: u64 = 400_000;

fn count_classes(seen: &[u64; 256]) -> Vec<(u8, u64)> {
    seen.iter().enumerate().filter(|(_, n)| **n > 0).map(|(c, n)| (c as u8, *n)).collect()
}

/// A quick look at a file: its header, its system and the classes of its first points.
pub fn scan(path: &Path) -> anyhow::Result<Info> {
    let format = Format::of(path).with_context(|| format!("{}: not a LiDAR file", path.display()))?;
    match format {
        Format::Las | Format::Laz => {
            let mut r = BufReader::new(std::fs::File::open(path)?);
            let f = las::read(&mut r)?;
            let (keys, ascii, wkt) = f.georef_records();
            let (mut crs, mut epsg) = keys.as_deref().map(|k| crs::of_geokeys(k, ascii.as_deref())).unwrap_or((Crs::Unknown, None));
            if crs == Crs::Unknown && let Some(w) = &wkt {
                crs = crs::of_wkt(w);
                epsg = None;
            }
            if crs == Crs::Unknown && let Some(w) = prj_beside(path) {
                crs = crs::of_wkt(&w);
            }
            let mut seen = [0u64; 256];
            f.points(r, 1, Some(SAMPLE), &mut |p| {
                seen[p.class as usize] += 1;
                true
            })?;
            Ok(Info { path: path.into(), format: if f.header.compressed { Format::Laz } else { Format::Las }, points: f.header.count, min: f.header.min, max: f.header.max, crs, epsg, classes: count_classes(&seen), cell: None })
        }
        Format::Text => {
            let mut seen = [0u64; 256];
            let (mut min, mut max) = ([f64::MAX; 3], [f64::MIN; 3]);
            let mut n = 0u64;
            text_points(path, &mut |p| {
                for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                    min[k] = min[k].min(v);
                    max[k] = max[k].max(v);
                }
                seen[p.class as usize] += 1;
                n += 1;
                true
            })?;
            if n == 0 {
                bail!("{}: no lines of x y z", path.display());
            }
            let crs = prj_beside(path).map(|w| crs::of_wkt(&w)).unwrap_or(Crs::Unknown);
            Ok(Info { path: path.into(), format, points: n, min, max, crs, epsg: None, classes: count_classes(&seen), cell: None })
        }
        Format::Raster => {
            let r = Raster::open(path)?;
            let (min_z, max_z) = r.values.iter().filter(|v| v.is_finite()).fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v as f64), b.max(v as f64)));
            let (a, b) = (r.at(0.0, 0.0), r.at(r.w as f64 - 1.0, r.h as f64 - 1.0));
            let n = r.values.iter().filter(|v| v.is_finite()).count() as u64;
            Ok(Info {
                path: path.into(),
                format,
                points: n,
                min: [a.x.min(b.x), a.y.min(b.y), min_z],
                max: [a.x.max(b.x), a.y.max(b.y), max_z],
                crs: r.crs,
                epsg: r.epsg,
                classes: vec![(2, n)],
                cell: Some(r.scale.x.abs()),
            })
        }
    }
}

/// Every point of a file handed to `f` (false from it stops).
pub fn each_point(info: &Info, f: &mut dyn FnMut(Point) -> bool) -> anyhow::Result<()> {
    let path = &info.path;
    match info.format {
        Format::Las | Format::Laz => {
            let mut r = BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
            let file = las::read(&mut r)?;
            file.points(r, 1, None, f)
        }
        Format::Text => text_points(path, f),
        Format::Raster => {
            let r = Raster::open(path)?;
            for j in 0..r.h {
                for i in 0..r.w {
                    let z = r.values[j * r.w + i];
                    if !z.is_finite() {
                        continue;
                    }
                    let p = r.at(i as f64, j as f64);
                    if !f(Point { x: p.x, y: p.y, z: z as f64, intensity: 0, class: 2 }) {
                        return Ok(());
                    }
                }
            }
            Ok(())
        }
    }
}

/// The well-known text of a `.prj` file beside the cloud.
fn prj_beside(path: &Path) -> Option<String> {
    std::fs::read_to_string(path.with_extension("prj")).ok().filter(|s| !s.trim().is_empty())
}

/// The points of a text file: a line's numbers split by spaces, tabs, commas or semicolons
/// are x y z, then the intensity and the class if there are more. Lines that are not
/// numbers (a heading) are passed over.
fn text_points(path: &Path, f: &mut dyn FnMut(Point) -> bool) -> anyhow::Result<()> {
    let r = BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
    let mut vals: Vec<f64> = Vec::with_capacity(8);
    for line in r.lines() {
        let line = line?;
        vals.clear();
        for w in line.split(|c: char| c == ' ' || c == '\t' || c == ',' || c == ';').filter(|w| !w.is_empty()) {
            match w.parse::<f64>() {
                Ok(v) => vals.push(v),
                Err(_) => break,
            }
        }
        if vals.len() < 3 {
            continue;
        }
        let intensity = vals.get(3).map(|v| v.clamp(0.0, 65535.0) as u16).unwrap_or(0);
        let class = vals.get(4).filter(|v| v.fract() == 0.0 && (0.0..=255.0).contains(*v)).map(|v| *v as u8).unwrap_or(0);
        if !f(Point { x: vals[0], y: vals[1], z: vals[2], intensity, class }) {
            break;
        }
    }
    Ok(())
}

/// An elevation raster with where it lies.
pub struct Raster {
    pub w: usize,
    pub h: usize,
    /// Heights, row 0 at the top (north); NaN where there is none.
    pub values: Vec<f32>,
    /// The top left pixel's middle, and the step to the next pixel right and down.
    pub corner: DVec2,
    pub scale: DVec2,
    pub crs: Crs,
    pub epsg: Option<u32>,
}

impl Raster {
    /// The place of pixel (i, j)'s middle.
    pub fn at(&self, i: f64, j: f64) -> DVec2 {
        self.corner + DVec2::new(i * self.scale.x, j * self.scale.y)
    }

    pub fn open(path: &Path) -> anyhow::Result<Raster> {
        use tiff::decoder::{Decoder, DecodingResult, Limits};
        use tiff::tags::Tag;
        let file = BufReader::new(std::fs::File::open(path)?);
        let mut d = Decoder::new(file).context("not a TIFF")?.with_limits(Limits::unlimited());
        let (w, h) = d.dimensions()?;
        let (w, h) = (w as usize, h as usize);
        let scale = d.get_tag_f64_vec(Tag::ModelPixelScaleTag).ok();
        let tie = d.get_tag_f64_vec(Tag::ModelTiepointTag).ok();
        let keys = d.get_tag_u16_vec(Tag::GeoKeyDirectoryTag).ok();
        let ascii = d.get_tag_ascii_string(Tag::Unknown(34737)).ok();
        let nodata = d.get_tag_ascii_string(Tag::GdalNodata).ok().and_then(|s| s.trim().trim_end_matches('\0').parse::<f64>().ok());
        let (mut crs, mut epsg) = keys.as_deref().map(|k| crs::of_geokeys(k, ascii.as_deref())).unwrap_or((Crs::Unknown, None));
        if crs == Crs::Unknown && let Some(wkt) = prj_beside(path) {
            crs = crs::of_wkt(&wkt);
            epsg = None;
        }
        // a pixel is an area unless the keys say it is a point (GTRasterTypeGeoKey 1025 = 2)
        let is_point = keys.as_deref().is_some_and(|k| k.len() > 4 && k[4..].chunks_exact(4).any(|e| e[0] == 1025 && e[1] == 0 && e[3] == 2));
        let half = if is_point { 0.0 } else { 0.5 };
        let (corner, step) = match (scale, tie) {
            (Some(s), Some(t)) if s.len() >= 2 && t.len() >= 6 => {
                let step = DVec2::new(s[0], -s[1]);
                (DVec2::new(t[3] + (half - t[0]) * step.x, t[4] + (half - t[1]) * step.y), step)
            }
            _ => match world_file(path) {
                Some((c, s)) => (c, s),
                // (no place at all: a metre a pixel, put where the view is)
                None => (DVec2::new(0.5, -0.5), DVec2::new(1.0, -1.0)),
            },
        };
        let values: Vec<f32> = match d.read_image()? {
            DecodingResult::U8(v) => v.into_iter().map(|x| x as f32).collect(),
            DecodingResult::U16(v) => v.into_iter().map(|x| x as f32).collect(),
            DecodingResult::U32(v) => v.into_iter().map(|x| x as f32).collect(),
            DecodingResult::I8(v) => v.into_iter().map(|x| x as f32).collect(),
            DecodingResult::I16(v) => v.into_iter().map(|x| x as f32).collect(),
            DecodingResult::I32(v) => v.into_iter().map(|x| x as f32).collect(),
            DecodingResult::F32(v) => v,
            DecodingResult::F64(v) => v.into_iter().map(|x| x as f32).collect(),
            _ => bail!("{}: a kind of pixel the import does not read", path.display()),
        };
        // (one band: several mean a picture, not heights; the first is taken)
        let bands = (values.len() / (w * h).max(1)).max(1);
        let values: Vec<f32> = values
            .into_iter()
            .step_by(bands)
            .map(|v| if !v.is_finite() || nodata.is_some_and(|n| (v as f64 - n).abs() < 1e-6) || v < -1.0e4 { f32::NAN } else { v })
            .collect();
        if values.len() < w * h {
            bail!("{}: fewer pixels than the picture's size", path.display());
        }
        Ok(Raster { w, h, values, corner, scale: step, crs, epsg })
    }
}

/// An ESRI world file beside a raster (`.tfw`, `.tifw`, `.wld`): the top left pixel's middle
/// and the pixel's step (rotation is not read).
fn world_file(path: &Path) -> Option<(DVec2, DVec2)> {
    for ext in ["tfw", "tifw", "tiffw", "wld"] {
        if let Ok(s) = std::fs::read_to_string(path.with_extension(ext)) {
            let v: Vec<f64> = s.lines().filter_map(|l| l.trim().parse().ok()).collect();
            if v.len() >= 6 {
                return Some((DVec2::new(v[4], v[5]), DVec2::new(v[0], v[3])));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lidar_text_points_and_scan() {
        let dir = std::env::temp_dir().join(format!("openmapper-lidar-xyz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("c.xyz");
        std::fs::write(&p, "X,Y,Z,I,C\n100.5,200.5,30.0,50,2\n101,201,31.5,60,5\n102 202 29\n").unwrap();
        let info = scan(&p).unwrap();
        assert_eq!(info.points, 3);
        assert!(info.classified());
        assert_eq!((info.min[2], info.max[2]), (29.0, 31.5));
        let mut n = 0;
        each_point(&info, &mut |pt| {
            n += 1;
            assert!(pt.x >= 100.0);
            true
        })
        .unwrap();
        assert_eq!(n, 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lidar_las_file_scans_with_its_system() {
        let dir = std::env::temp_dir().join(format!("openmapper-lidar-las-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("c.las");
        std::fs::write(&p, las::tests::synth(2, 0, &[(500_000.0, 5_800_000.0, 10.0, 1, 2), (500_010.0, 5_800_010.0, 12.0, 1, 1)], 25832)).unwrap();
        let info = scan(&p).unwrap();
        assert_eq!(info.crs, Crs::Utm { zone: 32, north: true, prefixed: false });
        assert_eq!(info.epsg, Some(25832));
        assert_eq!(info.points, 2);
        assert_eq!(info.classes, vec![(1, 1), (2, 1)]);
        let _ = std::fs::remove_dir_all(dir);
    }
}
