//! 3D buildings made from OpenStreetMap footprints, as Blender's blosm addon makes them: the
//! footprint (with its courtyards) raised into walls from its `min_height` to the eaves, a
//! roof of OSM's `roof:shape` on top (`roof`), facades and roofs textured in real metres with
//! textures drawn here (`texture`), and a packed UV layout for painting one picture per
//! building (`uv`, `export`).
//!
//! Each made building is one of openMapper's own objects (`crate::editable`), so it opens in
//! the mesh editor and in the Textures and looks window. They are kept in
//! `Sceneryobjects\openMapper\Buildings\<map>\`, all sharing one `texture` folder, each named
//! by a hash of what it is made of: the same building is made once, and made the same way
//! every time.

pub mod export;
pub mod poly;
pub mod roof;
pub mod skeleton;
pub mod texture;
pub mod uv;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};

use glam::{DVec2, DVec3, Vec2, Vec3};
use openmapper_mesh::{Face, Material, Mesh, Model, Part};
use sha2::{Digest, Sha256};

pub use roof::Shape;
use texture::{Facade, RoofLook};

use crate::install::Roots;
use crate::mapgen::buildings::{BuildingPlan, Use};

/// Changes whenever the same spec would make a different building (old ones are not reused).
const VERSION: u32 = 3;

/// The folder (below the content folder) the made buildings go in, one folder a map.
pub const FOLDER: &str = "Sceneryobjects\\openMapper\\Buildings";

/// The materials of a made building, in this order.
pub const UPPER: u32 = 0;
pub const GROUND: u32 = 1;
pub const CONCRETE: u32 = 2;
pub const ROOF: u32 = 3;

/// Everything a building is made from (local metres: x east, y north, from the object's
/// origin).
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    /// The footprint: outer ring counter-clockwise, courtyards clockwise, cleaned.
    pub rings: Vec<Vec<DVec2>>,
    /// Where the walls start (`min_height`) and the eaves.
    pub base: f64,
    pub eaves: f64,
    pub roof_height: f64,
    pub levels: u32,
    pub shape: Shape,
    /// The way the roof slopes (skillion) or across its ridge; none: from the footprint.
    pub direction: Option<DVec2>,
    pub across: bool,
    pub facade: Facade,
    pub wall: [u8; 3],
    pub roof_look: RoofLook,
    pub roof_colour: [u8; 3],
    /// How far the walls reach below the ground (so a slope does not show under them).
    pub sink: f64,
    /// A floor under it (closes the mesh; for a part that floats, such as over a passage).
    pub floor: bool,
}

impl Spec {
    /// A spec of a footprint (any orientation, `origin` taken off), cleaned; None if nothing
    /// is left of it.
    pub fn footprint(outline: &[DVec2], holes: &[Vec<DVec2>], origin: DVec2) -> Option<Vec<Vec<DVec2>>> {
        let local = |r: &[DVec2]| r.iter().map(|p| *p - origin).collect::<Vec<_>>();
        let mut outer = poly::clean(&local(outline), 0.05, 2.0)?;
        if poly::area(&outer) < 0.0 {
            outer.reverse();
        }
        if poly::area(&outer) < 1.0 {
            return None;
        }
        let mut rings = vec![outer];
        for h in holes {
            let Some(mut h) = poly::clean(&local(h), 0.05, 2.0) else { continue };
            if poly::area(&h) > 0.0 {
                h.reverse();
            }
            if poly::area(&h) > -1.0 || !h.iter().all(|p| poly::inside(&rings[0], *p)) {
                continue;
            }
            rings.push(h);
        }
        if !poly::simple(&rings) {
            rings.truncate(1);
            if !poly::simple(&rings) {
                // (an outline that crosses itself: its hull)
                rings[0] = poly::hull(&rings[0]);
            }
        }
        (rings[0].len() >= 3).then_some(rings)
    }

    /// The name of what it makes: the same for the same building, made with this version.
    pub fn key(&self) -> String {
        let mut h = Sha256::new();
        let q = |v: f64| ((v * 100.0).round() as i64).to_le_bytes();
        h.update(VERSION.to_le_bytes());
        for r in &self.rings {
            h.update((r.len() as u32).to_le_bytes());
            for p in r {
                h.update(q(p.x));
                h.update(q(p.y));
            }
        }
        for v in [self.base, self.eaves, self.roof_height, self.sink] {
            h.update(q(v));
        }
        h.update(self.levels.to_le_bytes());
        h.update([self.shape.code(), self.across as u8, self.floor as u8, self.facade as u8, self.roof_look as u8]);
        if let Some(d) = self.direction {
            h.update(q(d.x * 10.0));
            h.update(q(d.y * 10.0));
        }
        h.update(self.wall);
        h.update(self.roof_colour);
        let d = h.finalize();
        d[..6].iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// A colour rounded to steps of 8, so few textures are drawn for colours that are nearly alike.
fn round_colour(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| (v & 0xf8) | 4)
}

/// The spec of a building of the map generator's plan, its origin the footprint's first
/// corner (where the map generator puts it, heading 0).
pub fn spec_of(b: &BuildingPlan, seed: u64) -> Option<Spec> {
    let origin = *b.outline.first()?;
    let rings = Spec::footprint(&b.outline, &b.holes, origin)?;
    let levels = b.levels.max(1);
    let facade = match b.usage {
        Use::House => Facade::House,
        Use::Apartments => Facade::Apartments,
        Use::Commercial => Facade::Commercial,
        Use::Industrial => Facade::Industrial,
        Use::Public => Facade::Public,
        Use::Garage => Facade::Garage,
        Use::Church => Facade::Church,
        Use::Other if levels >= 4 => Facade::Apartments,
        Use::Other => Facade::House,
    };
    let pick = |pal: &[[u8; 3]], salt: u64| pal[((crate::mapgen::buildings::chance(b.osm_id, seed, salt) * pal.len() as f64) as usize).min(pal.len() - 1)];
    let shape = b.roof;
    let roof_look = RoofLook::from_osm(&b.roof_material).unwrap_or(match (shape, facade) {
        (Shape::Flat, _) => RoofLook::Gravel,
        (Shape::Dome | Shape::Onion, _) => RoofLook::Metal,
        (_, Facade::Industrial | Facade::Commercial | Facade::Garage) => RoofLook::Metal,
        _ => RoofLook::Tiles,
    });
    let base = b.min_height.max(0.0);
    let eaves = b.height.max(base + 0.5);
    let direction = b.roof_direction.map(|deg| {
        let r = deg.to_radians();
        DVec2::new(r.sin(), r.cos())
    });
    Some(Spec {
        rings,
        base,
        eaves,
        roof_height: if shape == Shape::Flat { 0.0 } else { b.roof_height.max(0.0) },
        levels,
        shape,
        direction,
        across: b.roof_across,
        facade,
        wall: round_colour(b.wall_colour.unwrap_or_else(|| pick(facade.palette(), 7))),
        roof_look,
        roof_colour: round_colour(b.roof_colour.unwrap_or_else(|| pick(roof_look.palette(), 8))),
        sink: if base > 0.0 { 0.0 } else { 1.5 },
        floor: base > 0.0,
    })
}

/// A made building: its mesh (materials [`UPPER`], [`GROUND`], [`CONCRETE`], [`ROOF`]) and
/// the roof it got.
pub struct Built {
    pub mesh: Mesh,
    #[cfg_attr(not(test), allow(dead_code))]
    pub shape: Shape,
}

struct Builder {
    mesh: Mesh,
}

impl Builder {
    fn face(&mut self, pts: &[DVec3], uvs: Vec<Vec2>, material: u32, smooth: bool) {
        if pts.len() < 3 {
            return;
        }
        let verts: Vec<u32> = pts.iter().map(|p| self.mesh.add_vertex(p.as_vec3())).collect();
        let mut f = Face::new(verts, uvs, material);
        f.smooth = smooth;
        self.mesh.faces.push(f);
    }

    /// A flat face with UVs projected on its plane, `size` metres a picture.
    fn planar(&mut self, pts: &[DVec3], material: u32, size: f64, smooth: bool) {
        let n = newell(pts);
        let uvs = pts.iter().map(|p| uv::project(p.as_vec3(), n, size as f32)).collect();
        self.face(pts, uvs, material, smooth);
    }
}

fn newell(pts: &[DVec3]) -> Vec3 {
    let mut n = DVec3::ZERO;
    for i in 0..pts.len() {
        let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
        n += DVec3::new((a.y - b.y) * (a.z + b.z), (a.z - b.z) * (a.x + b.x), (a.x - b.x) * (a.y + b.y));
    }
    n.normalize_or_zero().as_vec3()
}

/// The walls' bands from the bottom: (bottom height, material); the last runs up to the roof.
fn bands(s: &Spec) -> (Vec<(f64, u32)>, f64, f64) {
    let mut out = Vec::new();
    if s.base > 0.0 {
        // (a part standing on others: its storeys only)
        out.push((s.base, UPPER));
        return (out, s.base, (s.eaves - s.base) / s.levels as f64);
    }
    if s.sink > 0.0 {
        out.push((-s.sink, CONCRETE));
    }
    out.push((0.0, GROUND));
    if s.levels >= 2 {
        let storey = s.eaves / s.levels as f64;
        out.push((storey, UPPER));
        return (out, storey, storey);
    }
    // (one storey: a gable above it is wall of the storeys' kind, a window high in it)
    out.push((s.eaves, UPPER));
    (out, s.eaves, s.eaves.min(3.0))
}

/// Make the building.
pub fn build(s: &Spec) -> Built {
    let parapet = if s.shape == Shape::Flat || s.roof_height < 0.2 { if s.eaves - s.base >= 5.0 { 0.6 } else { 0.3 } } else { 0.0 };
    let r = roof::build(&roof::RoofIn { rings: &s.rings, eaves: s.eaves, height: s.roof_height, shape: s.shape, direction: s.direction, across: s.across, parapet });
    let roof_pts: Vec<DVec3> = r.faces.iter().flat_map(|f| f.pts.iter().copied()).collect();
    let top_at = |p: DVec2| roof_pts.iter().filter(|q| q.truncate().distance(p) < 1e-5).map(|q| q.z).fold(None, |m: Option<f64>, z| Some(m.map_or(z, |m| m.max(z)))).unwrap_or(r.rim);
    let mut b = Builder { mesh: Mesh::default() };
    let (bands, ground_top, storey) = bands(s);
    let bay = s.facade.bay();
    for ring in &s.rings {
        let n = ring.len();
        let perimeter: f64 = (0..n).map(|i| ring[i].distance(ring[(i + 1) % n])).sum();
        // (a whole number of ground floor tiles round the ring: no window cut where u wraps)
        let pairs = (perimeter / (2.0 * bay)).round().max(1.0);
        let bay = perimeter / (2.0 * pairs);
        let mut s0 = 0.0;
        for i in 0..n {
            let (a, c) = (ring[i], ring[(i + 1) % n]);
            let len = a.distance(c);
            // the roof's corners standing on this wall: its top line
            let mut line: Vec<(f64, DVec2, f64)> = vec![(0.0, a, top_at(a))];
            let d = (c - a) / len;
            let mut mids: Vec<(f64, DVec2, f64)> = roof_pts
                .iter()
                .filter_map(|q| {
                    let p = q.truncate();
                    let t = (p - a).dot(d);
                    (t > 1e-5 && t < len - 1e-5 && (p - a).perp_dot(d).abs() < 1e-5).then_some((t, a + d * t, q.z))
                })
                .collect();
            mids.sort_by(|x, y| x.0.total_cmp(&y.0));
            for m in mids {
                match line.last_mut() {
                    Some(l) if (l.0 - m.0).abs() < 1e-5 => l.2 = l.2.max(m.2),
                    _ => line.push(m),
                }
            }
            line.push((len, c, top_at(c)));
            let wall_uv = |t: f64, z: f64, mat: u32| -> Vec2 {
                let s = s0 + t;
                let (u, v) = match mat {
                    GROUND => (s / (2.0 * bay), 1.0 - z / ground_top),
                    UPPER => (s / bay, 1.0 - (z - ground_top) / storey),
                    _ => (s / texture::CONCRETE_SIZE, -z / texture::CONCRETE_SIZE),
                };
                Vec2::new(u as f32, v as f32)
            };
            let at = |p: DVec2, z: f64| DVec3::new(p.x, p.y, z);
            for (k, &(z0, mat)) in bands.iter().enumerate() {
                let mut pts = vec![at(a, z0), at(c, z0)];
                let mut ts = vec![(0.0, z0), (len, z0)];
                if let Some(&(z1, _)) = bands.get(k + 1) {
                    pts.extend([at(c, z1), at(a, z1)]);
                    ts.extend([(len, z1), (0.0, z1)]);
                } else {
                    for &(t, p, z) in line.iter().rev() {
                        pts.push(at(p, z));
                        ts.push((t, z));
                    }
                }
                let uvs = ts.iter().map(|&(t, z)| wall_uv(t, z, mat)).collect();
                b.face(&pts, uvs, mat, false);
            }
            s0 += len;
        }
    }
    for f in &r.faces {
        let (mat, size) = match f.part {
            roof::Part::Roof => (ROOF, s.roof_look.size()),
            roof::Part::Concrete => (CONCRETE, texture::CONCRETE_SIZE),
        };
        b.planar(&f.pts, mat, size, f.smooth);
    }
    if s.floor {
        let z = bands.first().map(|b| b.0).unwrap_or(s.base);
        if let Some(t) = poly::triangulate(&s.rings, DVec2::X, &[]) {
            for (_, ring) in poly::merge_triangles(&t.tris, |_| 0) {
                let pts: Vec<DVec3> = ring.iter().rev().map(|&i| DVec3::new(t.points[i].x, t.points[i].y, z)).collect();
                b.planar(&pts, CONCRETE, texture::CONCRETE_SIZE, false);
            }
        }
    }
    let mut mesh = b.mesh;
    mesh.weld(1e-4);
    Built { mesh, shape: r.shape }
}

/// The texels a side of a building's own plain texture (flat colours need no more; a painted
/// picture put in its place may be any size).
pub const PLAIN: u32 = 128;
const PLAIN_PAD: f32 = 2.0 / PLAIN as f32;

/// The name of a building's own texture (the one its plain look is in and a painted picture
/// replaces).
pub fn own_texture(key: &str) -> String {
    format!("B{key}_atlas.dds")
}

/// The openMapper object of a building, as it is made: no drawn textures. The walls and the
/// roof in flat colours on the packed UV layout (every wall and roof plane an island of its
/// own in 0..1, all at one scale, none overlapping), in one small texture of its own: the slot
/// a painted picture goes into (Textures and looks, or after its UV layout is exported).
fn source_of(s: &Spec, mesh: Mesh) -> crate::editable::Source {
    // (buses and cars hit its walls: the building is its own collision mesh)
    crate::editable::Source { name: format!("Building {}", s.key()), model: Model { parts: vec![Part::new("Building", mesh)], materials: vec![Material { name: "Building".into(), color: [1.0; 4], texture: Some(own_texture(&s.key())), specular: [0.05; 3], ..Default::default() }] }, collision: true, ..Default::default() }
}

/// The building's mesh on the packed layout (one material) and its plain texture: the walls
/// in the wall colour, the footing in concrete, the roof planes in the roof colour.
pub fn plain(s: &Spec) -> (Mesh, image::RgbaImage) {
    let mut mesh = build(s).mesh;
    let target = uv::packed(&mesh, PLAIN_PAD);
    let mut img = image::RgbaImage::from_pixel(PLAIN, PLAIN, image::Rgba([s.wall[0], s.wall[1], s.wall[2], 255]));
    for fi in 0..mesh.faces.len() {
        let colour = match mesh.faces[fi].material {
            ROOF => s.roof_colour,
            CONCRETE => [150, 148, 144],
            _ => continue,
        };
        for t in mesh.triangulate_face(fi) {
            let tri = t.map(|c| target[fi][c] * PLAIN as f32);
            fill_triangle(&mut img, tri, image::Rgba([colour[0], colour[1], colour[2], 255]));
        }
    }
    for (f, uvs) in mesh.faces.iter_mut().zip(target) {
        f.uvs = uvs;
        f.material = 0;
    }
    (mesh, img)
}

/// Paint a triangle (texel coordinates) and a texel round it, so its edge does not bleed.
fn fill_triangle(img: &mut image::RgbaImage, t: [glam::Vec2; 3], c: image::Rgba<u8>) {
    let lo = t[0].min(t[1]).min(t[2]).floor() - glam::Vec2::ONE;
    let hi = t[0].max(t[1]).max(t[2]).ceil() + glam::Vec2::ONE;
    let edge = |a: glam::Vec2, b: glam::Vec2, p: glam::Vec2| (b - a).perp_dot(p - a);
    let area = edge(t[0], t[1], t[2]);
    if area.abs() < 1e-9 {
        return;
    }
    for y in lo.y.max(0.0) as u32..(hi.y as u32).min(img.height()) {
        for x in lo.x.max(0.0) as u32..(hi.x as u32).min(img.width()) {
            // (the texel's middle, or within one texel of the triangle)
            let p = glam::Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            let inside = |p: glam::Vec2| {
                let (a, b, cc) = (edge(t[1], t[2], p) / area, edge(t[2], t[0], p) / area, edge(t[0], t[1], p) / area);
                a >= 0.0 && b >= 0.0 && cc >= 0.0
            };
            if [glam::Vec2::ZERO, glam::Vec2::X, -glam::Vec2::X, glam::Vec2::Y, -glam::Vec2::Y].iter().any(|d| inside(p + *d)) {
                img.put_pixel(x, y, c);
            }
        }
    }
}

/// Where the made building of `key` goes on map `map` (as the map names it).
pub fn rel_of(map: &str, key: &str) -> String {
    format!("{FOLDER}\\{}\\B{key}.sco", crate::editable::safe_name(map))
}

/// Whether an object is one of the made buildings.
pub fn is_generated(rel: &str) -> bool {
    rel.replace('/', "\\").to_ascii_lowercase().starts_with(&format!("{}\\", FOLDER.to_ascii_lowercase()))
}

/// Make the building (unless it is made already); its file as the map names it.
pub fn make(roots: &Roots, map: &str, s: &Spec) -> anyhow::Result<String> {
    let rel = rel_of(map, &s.key());
    if crate::editable::is_editable(roots, &rel) && crate::editable::sco_path(roots, &rel).is_some() {
        return Ok(rel);
    }
    let (dir, _) = crate::editable::folder_of(roots, &rel);
    let tex = dir.join("texture");
    std::fs::create_dir_all(&tex)?;
    let (mesh, img) = plain(s);
    std::fs::write(tex.join(own_texture(&s.key())), crate::import3d::textures::dds_dxt(&img, 0))?;
    crate::editable::save(roots, &rel, &source_of(s, mesh))?;
    Ok(rel)
}

/// Make many buildings at once (each different one once, the work shared out among threads):
/// each one's file, or None where it could not be written.
pub fn make_all(roots: &Roots, map: &str, specs: &[Spec]) -> Vec<Option<String>> {
    let keys: Vec<String> = specs.iter().map(|s| s.key()).collect();
    let mut first: HashMap<&str, usize> = HashMap::new();
    for (i, k) in keys.iter().enumerate() {
        first.entry(k.as_str()).or_insert(i);
    }
    let mut todo: Vec<usize> = first.values().copied().collect();
    todo.sort_unstable();
    let made: Vec<std::sync::Mutex<Option<String>>> = todo.iter().map(|_| std::sync::Mutex::new(None)).collect();
    parallel(todo.len(), |k| {
        let r = make(roots, map, &specs[todo[k]]).map_err(|e| log::warn!("building {}: {e}", keys[todo[k]])).ok();
        *made[k].lock().unwrap_or_else(|e| e.into_inner()) = r;
    });
    let by_key: HashMap<&str, Option<String>> = todo.iter().zip(made).map(|(&i, m)| (keys[i].as_str(), m.into_inner().unwrap_or_else(|e| e.into_inner()))).collect();
    keys.iter().map(|k| by_key.get(k.as_str()).cloned().flatten()).collect()
}

/// Run `f(0..n)` on a few threads.
fn parallel(n: usize, f: impl Fn(usize) + Sync) {
    let threads = std::thread::available_parallelism().map_or(4, |t| t.get()).clamp(1, 8).min(n.max(1));
    let next = AtomicUsize::new(0);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| loop {
                let k = next.fetch_add(1, Ordering::Relaxed);
                if k >= n {
                    break;
                }
                f(k);
            });
        }
    });
}

/// The buildings made for a map generator's plan, found by the plan's building.
#[derive(Default)]
pub struct Made {
    files: HashMap<(i64, u64, u64), String>,
}

fn plan_key(b: &BuildingPlan) -> Option<(i64, u64, u64)> {
    let p = b.outline.first()?;
    Some((b.osm_id, p.x.to_bits(), p.y.to_bits()))
}

impl Made {
    /// Make every building of the plan no catalogue model was put on.
    pub fn for_plan(roots: &Roots, map: &str, buildings: &[BuildingPlan], seed: u64) -> Made {
        let todo: Vec<(&BuildingPlan, Spec)> = buildings.iter().filter(|b| b.model.is_none()).filter_map(|b| Some((b, spec_of(b, seed)?))).collect();
        let specs: Vec<Spec> = todo.iter().map(|t| t.1.clone()).collect();
        let files = make_all(roots, map, &specs);
        Made { files: todo.iter().zip(files).filter_map(|((b, _), f)| Some((plan_key(b)?, f?))).collect() }
    }

    pub fn get(&self, b: &BuildingPlan) -> Option<String> {
        self.files.get(&plan_key(b)?).cloned()
    }
}

#[cfg(test)]
mod tests;
