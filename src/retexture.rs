//! Texture variants of an object: one model, many looks. A variant is a copy of the object's
//! `.sco` in `<object's folder>\Variants\<name>\` whose `[model]` points back at the
//! original's model, with a `texture` folder of its own holding only the pictures that differ.
//! openOMSI (and Omsi.exe) look for an object's textures in its own `.sco`'s `texture` folder
//! first, also when `[model]` takes the model from elsewhere (a "retexture"), and fall back to
//! the original's folders for the rest. So seventy bus stop signs are one model and seventy
//! small folders of pictures, each a click away in the Textures window.

use std::path::{Path, PathBuf};

/// The folder below an object's own folder its variants are kept in.
pub const VARIANTS: &str = "Variants";

/// How a picture is changed: colours turned, lightened, tinted, or another picture put in its
/// place (made the original's size).
#[derive(Debug, Clone, PartialEq)]
pub struct TexEdit {
    /// Another picture in its place.
    pub replace: Option<PathBuf>,
    /// Hue turned by so many degrees (-180..180).
    pub hue: f32,
    /// Saturation times this (0: grey, 1: as it is, 2: twice).
    pub saturation: f32,
    /// Added brightness (-1..1).
    pub brightness: f32,
    /// Contrast times this round mid grey (0..2).
    pub contrast: f32,
    /// A colour laid over it, and how much (0..1). The picture's light and dark are kept.
    pub tint: [u8; 3],
    pub tint_amount: f32,
    /// Mirrored left to right / upside down.
    pub flip_x: bool,
    pub flip_y: bool,
}

impl Default for TexEdit {
    fn default() -> TexEdit {
        TexEdit { replace: None, hue: 0.0, saturation: 1.0, brightness: 0.0, contrast: 1.0, tint: [255, 255, 255], tint_amount: 0.0, flip_x: false, flip_y: false }
    }
}

impl TexEdit {
    /// Nothing changed.
    pub fn is_identity(&self) -> bool {
        *self == TexEdit::default()
    }

    /// Only the colour work (no other picture, no mirroring).
    fn colours_changed(&self) -> bool {
        self.hue != 0.0 || self.saturation != 1.0 || self.brightness != 0.0 || self.contrast != 1.0 || self.tint_amount > 0.0
    }
}

/// A picture, RGBA, row by row from the top.
#[derive(Debug, Clone, PartialEq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Picture {
    pub fn read(path: &Path) -> anyhow::Result<Picture> {
        let img = omsi_texture::decode_file(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
        Ok(Picture { width: img.width, height: img.height, rgba: img.rgba })
    }

    /// Made at most `max` texels on its longer side (a preview).
    pub fn shrunk(&self, max: u32) -> Picture {
        let k = (max as f32 / self.width.max(self.height).max(1) as f32).min(1.0);
        if k >= 1.0 {
            return self.clone();
        }
        let (w, h) = (((self.width as f32 * k) as u32).max(1), ((self.height as f32 * k) as u32).max(1));
        self.resized(w, h)
    }

    fn resized(&self, w: u32, h: u32) -> Picture {
        let Some(src) = image::RgbaImage::from_raw(self.width, self.height, self.rgba.clone()) else { return self.clone() };
        let s = image::imageops::resize(&src, w, h, image::imageops::FilterType::Triangle);
        Picture { width: w, height: h, rgba: s.into_raw() }
    }
}

/// `base` changed as `e` says; `other` is the picture `e.replace` names, already read.
pub fn apply(base: &Picture, other: Option<&Picture>, e: &TexEdit) -> Picture {
    // (another picture takes the original's size, so the model's UVs fit it the same)
    let mut p = match other {
        Some(o) if o.width != base.width || o.height != base.height => o.resized(base.width, base.height),
        Some(o) => o.clone(),
        None => base.clone(),
    };
    if e.flip_x || e.flip_y {
        let (w, h) = (p.width as usize, p.height as usize);
        let src = p.rgba.clone();
        for y in 0..h {
            for x in 0..w {
                let sx = if e.flip_x { w - 1 - x } else { x };
                let sy = if e.flip_y { h - 1 - y } else { y };
                p.rgba[(y * w + x) * 4..][..4].copy_from_slice(&src[(sy * w + sx) * 4..][..4]);
            }
        }
    }
    if e.colours_changed() {
        let tint = [e.tint[0] as f32 / 255.0, e.tint[1] as f32 / 255.0, e.tint[2] as f32 / 255.0];
        for px in p.rgba.chunks_exact_mut(4) {
            let mut c = [px[0] as f32 / 255.0, px[1] as f32 / 255.0, px[2] as f32 / 255.0];
            if e.hue != 0.0 || e.saturation != 1.0 {
                let (h, s, v) = to_hsv(c);
                c = from_hsv((h + e.hue / 360.0).rem_euclid(1.0), (s * e.saturation).clamp(0.0, 1.0), v);
            }
            if e.tint_amount > 0.0 {
                // (the tint takes the picture's lightness: a white sign becomes the colour, its
                // black letters stay black)
                let l = 0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2];
                for i in 0..3 {
                    c[i] += (tint[i] * l * 1.6).min(1.0).max(tint[i] * l) * e.tint_amount - c[i] * e.tint_amount;
                }
            }
            for v in &mut c {
                *v = ((*v - 0.5) * e.contrast + 0.5 + e.brightness).clamp(0.0, 1.0);
            }
            px[0] = (c[0] * 255.0).round() as u8;
            px[1] = (c[1] * 255.0).round() as u8;
            px[2] = (c[2] * 255.0).round() as u8;
        }
    }
    p
}

fn to_hsv(c: [f32; 3]) -> (f32, f32, f32) {
    let (r, g, b) = (c[0], c[1], c[2]);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d <= 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if max == g {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max <= 0.0 { 0.0 } else { d / max };
    (h, s, max)
}

fn from_hsv(h: f32, s: f32, v: f32) -> [f32; 3] {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    match (i as i32).rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

/// A name fit for a folder: letters, digits, spaces, `-` and `_` (others become `_`).
pub fn clean_name(name: &str) -> String {
    let s: String = name.trim().chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect();
    let s = s.trim().trim_matches('.').to_string();
    if s.is_empty() { "Variant".into() } else { s }
}

/// The original of a variant (`…\Obj\Variants\Red\obj.sco` → `…\Obj\obj.sco`), if `sco` is one.
pub fn base_of(sco: &Path) -> Option<PathBuf> {
    let file = sco.file_name()?;
    let name_dir = sco.parent()?;
    let variants = name_dir.parent()?;
    if !variants.file_name()?.to_string_lossy().eq_ignore_ascii_case(VARIANTS) {
        return None;
    }
    let base = variants.parent()?.join(file);
    base.is_file().then_some(base)
}

/// The same for a path as the map names it (backslashes, relative to its content root).
pub fn base_rel(rel: &str) -> Option<String> {
    let parts: Vec<&str> = rel.split(['\\', '/']).collect();
    let n = parts.len();
    (n >= 4 && parts[n - 3].eq_ignore_ascii_case(VARIANTS)).then(|| {
        let mut v: Vec<&str> = parts[..n - 3].to_vec();
        v.push(parts[n - 1]);
        v.join("\\")
    })
}

/// The variant `name`'s path as the map names it, for the original `base_rel`.
pub fn variant_rel(base_rel: &str, name: &str) -> String {
    let (dir, file) = base_rel.rsplit_once('\\').unwrap_or(("", base_rel));
    let name = clean_name(name);
    if dir.is_empty() { format!("{VARIANTS}\\{name}\\{file}") } else { format!("{dir}\\{VARIANTS}\\{name}\\{file}") }
}

/// The variants made of an original: (name, its `.sco`), by name.
pub fn list_variants(base_sco: &Path) -> Vec<(String, PathBuf)> {
    let (Some(dir), Some(file)) = (base_sco.parent(), base_sco.file_name()) else { return Vec::new() };
    let Ok(rd) = std::fs::read_dir(dir.join(VARIANTS)) else { return Vec::new() };
    let mut out: Vec<(String, PathBuf)> = rd
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| {
            let p = e.path().join(file);
            p.is_file().then(|| (e.file_name().to_string_lossy().to_string(), p))
        })
        .collect();
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    out
}

/// A free name for a new variant: "Variant 2", "Variant 3"…
pub fn free_name(base_sco: &Path) -> String {
    let taken: Vec<String> = list_variants(base_sco).into_iter().map(|v| v.0.to_lowercase()).collect();
    (2..).map(|i| format!("Variant {i}")).find(|n| !taken.contains(&n.to_lowercase())).unwrap()
}

/// Keywords whose value lines are paths, relative to the `.sco`'s folder: (keyword, the
/// number of lines is given first).
const PATH_KEYS: &[(&str, bool)] = &[
    ("model", false),
    ("collision_mesh", false),
    ("crossing_heightdeformation", false),
    ("sound", false),
    ("sound_ai", false),
    ("paths", false),
    ("passengercabin", false),
    ("lua_script", false),
    ("script", true),
    ("varnamelist", true),
    ("stringvarnamelist", true),
    ("constfile", true),
];

/// The text of a variant's `.sco` made from the original's: every path made to reach back
/// two folders up (`..\..\`), `[model]` set to the original's model (or the original `.sco`
/// itself, whose meshes it then reads), and its name in the catalogue with the variant's.
pub fn variant_sco_text(original: &str, base_file: &str, name: &str) -> String {
    let lines: Vec<&str> = original.lines().collect();
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 4);
    let mut has_model = false;
    let mut has_name = false;
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let key = line.trim();
        let kw = key.strip_prefix('[').and_then(|k| k.strip_suffix(']')).map(|k| k.to_ascii_lowercase());
        out.push(line.to_string());
        i += 1;
        let Some(kw) = kw else { continue };
        if kw == "friendlyname" && i < lines.len() {
            has_name = true;
            out.push(format!("{} ({})", lines[i].trim_end(), name));
            i += 1;
            continue;
        }
        let Some(&(_, counted)) = PATH_KEYS.iter().find(|(k, _)| *k == kw) else { continue };
        if kw == "model" {
            has_model = true;
        }
        let n = if counted {
            let Some(c) = lines.get(i) else { continue };
            out.push(c.to_string());
            i += 1;
            c.trim().parse::<usize>().unwrap_or(0)
        } else {
            1
        };
        for _ in 0..n {
            let Some(v) = lines.get(i) else { break };
            out.push(up_two(v));
            i += 1;
        }
    }
    let mut text = String::new();
    if !has_model {
        // (an object with its meshes in the `.sco` itself: the variant reads them from there)
        text.push_str(&format!("[model]\r\n..\\..\\{base_file}\r\n\r\n"));
    }
    if !has_name {
        text.push_str(&format!("[friendlyname]\r\n{} ({name})\r\n\r\n", base_file.trim_end_matches(".sco").trim_end_matches(".SCO")));
    }
    text.push_str(&out.join("\r\n"));
    text.push_str("\r\n");
    text
}

/// A path relative to the original's folder, made relative to a folder two below it.
fn up_two(v: &str) -> String {
    let t = v.trim();
    if t.is_empty() || Path::new(t).is_absolute() || t.contains(':') {
        return v.to_string();
    }
    format!("..\\..\\{t}")
}

/// Write (or rewrite) the variant `name` of the original `base_sco`: its `.sco` and its
/// `texture` folder. Returns the variant's `.sco`.
pub fn write_variant(base_sco: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let dir = base_sco.parent().ok_or_else(|| anyhow::anyhow!("no folder"))?.join(VARIANTS).join(clean_name(name));
    let file = base_sco.file_name().ok_or_else(|| anyhow::anyhow!("no file"))?.to_string_lossy().to_string();
    std::fs::create_dir_all(dir.join("texture"))?;
    let bytes = std::fs::read(base_sco)?;
    // (OMSI's files are Windows-1252 more often than not: kept byte for byte where not UTF-8)
    let original: String = match String::from_utf8(bytes.clone()) {
        Ok(s) => s,
        Err(_) => bytes.iter().map(|&b| b as char).collect(),
    };
    let text = variant_sco_text(&original, &file, name);
    let out = dir.join(&file);
    let body: Vec<u8> = if text.is_ascii() || std::str::from_utf8(&bytes).is_ok() { text.into_bytes() } else { text.chars().map(|c| c as u32 as u8).collect() };
    std::fs::write(&out, body)?;
    Ok(out)
}

/// The picture `texture` (a name as the model asks for it) written into the variant's own
/// folder. Always as an uncompressed DDS: openOMSI and Omsi.exe take a `.dds` of the same name
/// before any other format, so it is the one found whatever the model names.
pub fn write_texture(variant_sco: &Path, texture: &Path, pic: &Picture) -> anyhow::Result<PathBuf> {
    let dir = variant_sco.parent().ok_or_else(|| anyhow::anyhow!("no folder"))?.join("texture");
    std::fs::create_dir_all(&dir)?;
    let stem = texture.file_stem().ok_or_else(|| anyhow::anyhow!("no name"))?.to_string_lossy().to_string();
    let out = dir.join(format!("{stem}.dds"));
    std::fs::write(&out, crate::doc::dds::rgba(pic.width, pic.height, &pic.rgba))?;
    Ok(out)
}

/// A texture of the variant put back as the original's: its own copy taken away.
pub fn reset_texture(variant_sco: &Path, texture: &Path) -> std::io::Result<()> {
    let Some(dir) = variant_sco.parent().map(|d| d.join("texture")) else { return Ok(()) };
    let Some(stem) = texture.file_stem().map(|s| s.to_string_lossy().to_lowercase()) else { return Ok(()) };
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.file_stem().map(|s| s.to_string_lossy().to_lowercase()) == Some(stem.clone()) {
                std::fs::remove_file(p)?;
            }
        }
    }
    Ok(())
}

/// The variant deleted (its folder, pictures and all). The map's objects of it must have been
/// put back on another first.
pub fn delete_variant(variant_sco: &Path) -> std::io::Result<()> {
    let Some(dir) = variant_sco.parent() else { return Ok(()) };
    if base_of(variant_sco).is_none() {
        return Err(std::io::Error::other("not a variant"));
    }
    std::fs::remove_dir_all(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variant_sco_reaches_back_to_the_original() {
        let sco = "[friendlyname]\r\nBus stop sign\r\n\r\n[mesh]\r\nmodel\\sign.o3d\r\n\r\n[script]\r\n2\r\nscript\\a.osc\r\nscript\\b.osc\r\n\r\n[busstop]\r\n";
        let v = variant_sco_text(sco, "sign.sco", "Red");
        assert!(v.starts_with("[model]\r\n..\\..\\sign.sco\r\n"), "{v}");
        assert!(v.contains("Bus stop sign (Red)"));
        assert!(v.contains("[script]\r\n2\r\n..\\..\\script\\a.osc\r\n..\\..\\script\\b.osc"));
        // (the inline meshes stay: they are read from the original through [model])
        assert!(v.contains("[mesh]\r\nmodel\\sign.o3d"));
        let with_model = "[model]\r\nmodel\\sign.cfg\r\n[busstop]\r\n";
        let v = variant_sco_text(with_model, "sign.sco", "Blue");
        assert!(v.contains("[model]\r\n..\\..\\model\\sign.cfg"));
        assert_eq!(v.matches("[model]").count(), 1);
    }

    #[test]
    fn names_of_variants_and_originals() {
        assert_eq!(variant_rel("Sceneryobjects\\Stops\\sign.sco", "Red / 2"), "Sceneryobjects\\Stops\\Variants\\Red _ 2\\sign.sco");
        assert_eq!(base_rel("Sceneryobjects\\Stops\\Variants\\Red\\sign.sco").as_deref(), Some("Sceneryobjects\\Stops\\sign.sco"));
        assert_eq!(base_rel("Sceneryobjects\\Stops\\sign.sco"), None);
        assert_eq!(clean_name("  "), "Variant");
    }

    #[test]
    fn variants_are_written_and_found() {
        let root = std::env::temp_dir().join(format!("om_retex_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let base = root.join("sign.sco");
        std::fs::write(&base, "[mesh]\r\nsign.o3d\r\n").unwrap();
        assert_eq!(free_name(&base), "Variant 2");
        let v = write_variant(&base, "Red").unwrap();
        assert_eq!(base_of(&v), Some(base.clone()));
        let pic = Picture { width: 2, height: 1, rgba: vec![255, 0, 0, 255, 0, 0, 255, 255] };
        let t = write_texture(&v, Path::new("C:/x/sign.bmp"), &pic).unwrap();
        assert!(t.ends_with("texture/sign.dds"));
        assert!(t.starts_with(v.parent().unwrap()));
        assert_eq!(list_variants(&base).len(), 1);
        reset_texture(&v, Path::new("sign.bmp")).unwrap();
        assert!(!t.exists());
        delete_variant(&v).unwrap();
        assert!(list_variants(&base).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn colours_turn_and_tint() {
        let red = Picture { width: 1, height: 1, rgba: vec![255, 0, 0, 255] };
        let e = TexEdit { hue: 120.0, ..Default::default() };
        assert_eq!(apply(&red, None, &e).rgba, vec![0, 255, 0, 255]);
        let e = TexEdit { saturation: 0.0, ..Default::default() };
        let g = apply(&red, None, &e).rgba;
        assert!(g[0] == g[1] && g[1] == g[2]);
        let flip = Picture { width: 2, height: 1, rgba: vec![1, 1, 1, 1, 2, 2, 2, 2] };
        let e = TexEdit { flip_x: true, ..Default::default() };
        assert_eq!(apply(&flip, None, &e).rgba, vec![2, 2, 2, 2, 1, 1, 1, 1]);
        let other = Picture { width: 1, height: 1, rgba: vec![9, 9, 9, 255] };
        let e = TexEdit { replace: Some("x.png".into()), ..Default::default() };
        let r = apply(&flip, Some(&other), &e);
        assert_eq!((r.width, r.height), (2, 1), "another picture takes the original's size");
        assert!(TexEdit::default().is_identity());
    }

    /// The editor's own object reader (as openOMSI's) takes the variant's picture from the
    /// variant's own `texture` folder and everything else from the original: for an object
    /// with its meshes in the `.sco` and for one with a `[model]` file.
    #[test]
    fn a_variant_wears_its_own_picture() {
        use openmapper_mesh::primitives::Primitive;
        for with_model_file in [false, true] {
            let root = std::env::temp_dir().join(format!("om_retex_load_{}_{with_model_file}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            let obj = root.join("Sceneryobjects").join("Stops");
            std::fs::create_dir_all(obj.join("model")).unwrap();
            std::fs::create_dir_all(obj.join("texture")).unwrap();
            let mesh = Primitive::Plane { size: glam::Vec2::new(1.0, 1.0) }.build();
            let mat = openmapper_mesh::Material { name: "sign".into(), color: [1.0; 4], texture: Some("sign.bmp".into()), ..Default::default() };
            let (bytes, _) = openmapper_mesh::export::to_o3d(&mesh, &[mat]);
            std::fs::write(obj.join("model").join("sign.o3d"), bytes).unwrap();
            let pic = |c: u8| image::RgbaImage::from_pixel(4, 4, image::Rgba([c, c, c, 255]));
            pic(200).save(obj.join("texture").join("sign.bmp")).unwrap();
            let base = obj.join("sign.sco");
            if with_model_file {
                std::fs::write(obj.join("model").join("sign.cfg"), "[mesh]\r\nsign.o3d\r\n").unwrap();
                std::fs::write(&base, "[friendlyname]\r\nSign\r\n[model]\r\nmodel\\sign.cfg\r\n").unwrap();
            } else {
                std::fs::write(&base, "[friendlyname]\r\nSign\r\n[mesh]\r\nmodel\\sign.o3d\r\n").unwrap();
            }
            let v = write_variant(&base, "Red").unwrap();
            let red = Picture { width: 4, height: 4, rgba: [255, 0, 0, 255].repeat(16) };
            write_texture(&v, Path::new("sign.bmp"), &red).unwrap();
            let tex = |sco: &Path| {
                let m = crate::assets::load_object(sco, &root, &root).expect("the object reads");
                assert!(!m.parts.is_empty(), "its mesh is there");
                m.parts[0].materials.iter().find_map(|mt| mt.texture.clone()).expect("a texture")
            };
            let t = tex(&base);
            assert!(t.ends_with("Stops/texture/sign.bmp"), "the original wears its own: {}", t.display());
            let t = tex(&v);
            assert!(t.ends_with("Variants/Red/texture/sign.dds"), "the variant wears its own: {}", t.display());
            let _ = std::fs::remove_dir_all(&root);
        }
    }
}
