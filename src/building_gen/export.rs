//! A made building taken out of openMapper: as a Wavefront OBJ with its textures (as PNG), or
//! as its UV layout to paint on.
//!
//! The layout is the packed one ([`super::uv::packed`]): every wall and roof plane an island
//! of its own in one picture. The first time it is asked for, the building is given that
//! layout and one texture of its own, `<name>_atlas.dds`, with its present look baked into
//! it, so it looks the same; the layout's picture and that texture (as PNG) are written for
//! painting, and the painted picture goes back on through the Textures and looks window.

use std::path::{Path, PathBuf};

use glam::{Mat4, Vec2};
use openmapper_mesh::bake::{self, BakeKind};
use openmapper_mesh::export::{ExportObject, Format, Scene};
use openmapper_mesh::{Material, Model, Part};

use crate::editable;
use crate::i18n::tr;
use crate::install::Roots;

/// The packed picture's size (texels a side) and its islands' margin.
pub const ATLAS: u32 = 2048;
const MARGIN: u32 = 8;

fn texture_dir(roots: &Roots, rel: &str) -> PathBuf {
    editable::folder_of(roots, rel).0.join("texture")
}

fn read_picture(path: &Path) -> anyhow::Result<image::RgbaImage> {
    let img = omsi_texture::decode_file(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
    image::RgbaImage::from_raw(img.width, img.height, img.rgba).ok_or_else(|| anyhow::anyhow!("{}: bad picture", path.display()))
}

fn load(roots: &Roots, rel: &str) -> anyhow::Result<editable::Source> {
    editable::load(roots, rel).ok_or_else(|| anyhow::anyhow!("{}", tr("This object has no openMapper source", "У этого объекта нет исходника openMapper")))
}

/// Write the building as `path` (.obj), its `.mtl` and its textures as PNG beside it; the
/// files written.
pub fn export_obj(roots: &Roots, rel: &str, path: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let src = load(roots, rel)?;
    let out_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let tex_dir = texture_dir(roots, rel);
    let mut materials = src.model.materials.clone();
    let mut pngs = Vec::new();
    for m in &mut materials {
        let Some(t) = m.texture.clone() else { continue };
        let png = Path::new(&t).with_extension("png").file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        match read_picture(&tex_dir.join(&t)) {
            Ok(img) => {
                img.save(out_dir.join(&png))?;
                pngs.push(out_dir.join(&png));
                m.texture = Some(png);
            }
            Err(e) => {
                log::warn!("{e}");
                m.texture = None;
            }
        }
    }
    let stem = Path::new(rel.rsplit('\\').next().unwrap_or("Building")).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let scene = Scene { objects: vec![ExportObject { name: stem, mesh: src.model.joined(), transform: Mat4::IDENTITY }], materials };
    let dir = out_dir.clone();
    let mut written = openmapper_mesh::export::export(&scene, Format::Obj, path, &|n: &str| Some(dir.join(n)))?;
    written.extend(pngs);
    Ok(written)
}

/// The atlas texture's name of a building.
pub fn atlas_name(rel: &str) -> String {
    let stem = Path::new(rel.rsplit('\\').next().unwrap_or("Building")).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    format!("{stem}_atlas.dds")
}

/// Whether the building has its packed layout and texture already.
pub fn is_packed(src: &editable::Source, rel: &str) -> bool {
    src.model.materials.len() == 1 && src.model.materials[0].texture.as_deref() == Some(atlas_name(rel).as_str())
}

/// Give the building the packed layout and a texture of its own with its look baked in.
pub fn to_packed(roots: &Roots, rel: &str, src: &mut editable::Source) -> anyhow::Result<()> {
    let mut mesh = src.model.joined();
    let target = super::uv::packed(&mesh, MARGIN as f32 / ATLAS as f32);
    let tex_dir = texture_dir(roots, rel);
    let textures = |name: &str| read_picture(&tex_dir.join(name)).ok().map(|i| bake::Image::from_rgba8(i.width(), i.height(), i.as_raw()));
    let mut img = bake::bake(&mesh, &target, &src.model.materials, &textures, &BakeKind::Color, ATLAS, MARGIN);
    for p in &mut img.pixels {
        p[3] = 1.0;
    }
    let pic = image::RgbaImage::from_raw(ATLAS, ATLAS, img.to_rgba8()).ok_or_else(|| anyhow::anyhow!("bake"))?;
    std::fs::create_dir_all(&tex_dir)?;
    let name = atlas_name(rel);
    std::fs::write(tex_dir.join(&name), crate::import3d::textures::dds_dxt(&pic, 0))?;
    for (f, uvs) in mesh.faces.iter_mut().zip(target) {
        f.uvs = uvs;
        f.material = 0;
    }
    src.model = Model { parts: vec![Part::new("Building", mesh)], materials: vec![Material { name: "Atlas".into(), color: [1.0; 4], texture: Some(name), specular: [0.05; 3], ..Default::default() }] };
    editable::save(roots, rel, src)
}

/// A building of its own to paint: a copy of `rel` beside it (`<name>_p<n>.sco`) with the
/// packed layout and its present look baked into its own texture. The building `rel` itself
/// and its other copies on the map are left as they are. A building that is such a copy
/// already is its own.
pub fn painted_copy(roots: &Roots, rel: &str) -> anyhow::Result<String> {
    let mut src = load(roots, rel)?;
    if is_packed(&src, rel) {
        return Ok(rel.to_string());
    }
    let stem = rel.strip_suffix(".sco").unwrap_or(rel);
    let out = (1..10_000).map(|n| format!("{stem}_p{n}.sco")).find(|r| editable::sco_path(roots, r).is_none()).ok_or_else(|| anyhow::anyhow!("no free name"))?;
    src.name = format!("{} ({})", src.name, tr("painted", "раскраска"));
    to_packed(roots, &out, &mut src)?;
    Ok(out)
}

/// Write the building's UV layout (packed, [`ATLAS`] texels square) as `png`, and its
/// texture as `<png's name>_texture.png` beside it; the building must have the packed layout
/// ([`painted_copy`]). The files written.
pub fn export_uv(roots: &Roots, rel: &str, png: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let src = load(roots, rel)?;
    anyhow::ensure!(is_packed(&src, rel), "not a painted copy");
    let mesh = src.model.joined();
    let mut tris: Vec<[Vec2; 3]> = Vec::new();
    for (fi, f) in mesh.faces.iter().enumerate() {
        for t in mesh.triangulate_face(fi) {
            tris.push(t.map(|c| f.uvs[c]));
        }
    }
    crate::uv_grid::layout(&tris, ATLAS, None).save(png)?;
    let stem = png.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let tex = png.with_file_name(format!("{stem}_texture.png"));
    // (the texture at the layout's size, to paint on over it)
    let pic = read_picture(&texture_dir(roots, rel).join(atlas_name(rel)))?;
    image::imageops::resize(&pic, ATLAS, ATLAS, image::imageops::FilterType::Nearest).save(&tex)?;
    Ok(vec![png.to_path_buf(), tex])
}
