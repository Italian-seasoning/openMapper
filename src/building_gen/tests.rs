use glam::{DVec2, Vec2, Vec3};

use super::texture::{Facade, RoofLook};
use super::*;

fn ring(p: &[(f64, f64)]) -> Vec<DVec2> {
    p.iter().map(|&(x, y)| DVec2::new(x, y)).collect()
}

fn spec(rings: Vec<Vec<DVec2>>, shape: Shape) -> Spec {
    Spec {
        rings,
        base: 0.0,
        eaves: 9.0,
        roof_height: 4.0,
        levels: 3,
        shape,
        direction: None,
        across: false,
        facade: Facade::Apartments,
        wall: [220, 210, 190],
        roof_look: RoofLook::Tiles,
        roof_colour: [150, 70, 50],
        sink: 1.5,
        floor: true,
    }
}

fn rect() -> Vec<DVec2> {
    ring(&[(0.0, 0.0), (24.0, 0.0), (24.0, 10.0), (0.0, 10.0)])
}

fn l_shape() -> Vec<DVec2> {
    ring(&[(0.0, 0.0), (20.0, 0.0), (20.0, 8.0), (8.0, 8.0), (8.0, 20.0), (0.0, 20.0)])
}

fn courtyard() -> Vec<Vec<DVec2>> {
    vec![ring(&[(0.0, 0.0), (30.0, 0.0), (30.0, 30.0), (0.0, 30.0)]), ring(&[(10.0, 10.0), (10.0, 20.0), (20.0, 20.0), (20.0, 10.0)])]
}

const ALL: [Shape; 12] = [Shape::Flat, Shape::Gabled, Shape::Hipped, Shape::HalfHipped, Shape::Pyramidal, Shape::Skillion, Shape::Gambrel, Shape::Saltbox, Shape::Round, Shape::Mansard, Shape::Dome, Shape::Onion];

fn volume(m: &Mesh) -> f32 {
    let t = m.triangles(0.0);
    t.indices.chunks(3).map(|c| t.positions[c[0] as usize].dot(t.positions[c[1] as usize].cross(t.positions[c[2] as usize]))).sum::<f32>() / 6.0
}

fn top(m: &Mesh) -> f32 {
    m.positions.iter().map(|p| p.z).fold(f32::MIN, f32::max)
}

fn check(s: &Spec, what: &str) -> Built {
    let b = build(s);
    let m = &b.mesh;
    assert!(m.is_valid(), "{what}");
    let open: Vec<_> = m.edge_faces().into_iter().filter(|(_, f)| f.len() != 2).collect();
    assert!(open.is_empty(), "{what} ({:?}): {} edges not shared by two faces, e.g. {:?}", b.shape, open.len(), open.iter().take(3).map(|(e, _)| (m.positions[e.0 as usize], m.positions[e.1 as usize])).collect::<Vec<_>>());
    // faces out: the volume comes out positive, about what the walls hold
    let v = volume(m);
    let walls = s.rings.iter().map(|r| poly::area(r)).sum::<f64>() as f32 * (s.eaves + s.sink) as f32;
    assert!(v > walls * 0.98, "{what}: volume {v} < {walls}");
    assert!(m.positions.iter().all(|p| p.z >= -s.sink as f32 - 1e-4), "{what}");
    for f in &m.faces {
        assert!(f.uvs.iter().all(|uv| uv.is_finite()), "{what}");
    }
    b
}

#[test]
fn every_roof_shape_closes_on_a_rectangle_at_its_height() {
    for shape in ALL {
        let s = spec(vec![rect()], shape);
        let b = check(&s, &format!("{shape:?}"));
        let want = if shape == Shape::Flat { 9.6 } else { 13.0 };
        assert!((top(&b.mesh) - want).abs() < 1e-3, "{shape:?}: top {} not {want}", top(&b.mesh));
        assert_eq!(b.shape, shape, "made as asked");
    }
}

#[test]
fn every_roof_shape_closes_on_an_l_and_round_a_courtyard() {
    for shape in ALL {
        let b = check(&spec(vec![l_shape()], shape), &format!("L {shape:?}"));
        if shape != Shape::Flat {
            assert!((top(&b.mesh) - 13.0).abs() < 1e-3, "L {shape:?}: {}", top(&b.mesh));
        }
        let b = check(&spec(courtyard(), shape), &format!("courtyard {shape:?}"));
        assert!(top(&b.mesh) > 9.0);
    }
    // the hipped L is the skeleton's: its ridges meet at the inner corner
    let b = build(&spec(vec![l_shape()], Shape::Hipped));
    assert_eq!(b.shape, Shape::Hipped);
    let b = build(&spec(courtyard(), Shape::Hipped));
    assert_eq!(b.shape, Shape::Hipped);
}

#[test]
fn a_courtyard_is_open_to_the_sky() {
    let b = build(&spec(courtyard(), Shape::Flat));
    // no roof face covers the courtyard's middle
    let mid = Vec3::new(15.0, 15.0, 0.0);
    for (fi, f) in b.mesh.faces.iter().enumerate() {
        if f.material != ROOF {
            continue;
        }
        for t in b.mesh.triangulate_face(fi) {
            let p: Vec<Vec2> = t.iter().map(|&c| b.mesh.positions[f.verts[c] as usize].truncate()).collect();
            let s = |a: Vec2, b: Vec2| (b - a).perp_dot(mid.truncate() - a);
            assert!(!(s(p[0], p[1]) > 0.0 && s(p[1], p[2]) > 0.0 && s(p[2], p[0]) > 0.0), "the courtyard is roofed over");
        }
    }
    // and its walls face into it
    let inner = b.mesh.faces.iter().enumerate().filter(|(_, f)| f.material == GROUND).map(|(i, _)| i).filter(|&i| {
        let c = b.mesh.face_center(i);
        (10.0..=20.0).contains(&c.x) && (10.0..=20.0).contains(&c.y)
    });
    for i in inner {
        let c = b.mesh.face_center(i);
        assert!(b.mesh.face_normal(i).truncate().dot(c.truncate() - Vec2::new(15.0, 15.0)) < 0.0);
    }
}

#[test]
fn facades_run_on_round_the_walls_one_storey_a_picture() {
    let s = spec(vec![rect()], Shape::Flat);
    let b = build(&s);
    let m = &b.mesh;
    // the upper storeys: v whole numbers at the floors, u in bays
    for f in m.faces.iter().filter(|f| f.material == UPPER) {
        for (c, &v) in f.verts.iter().enumerate() {
            let z = m.positions[v as usize].z as f64;
            let storey = 3.0;
            let want = 1.0 - (z - storey) / storey;
            assert!((f.uvs[c].y as f64 - want).abs() < 1e-4, "v {} at z {z}", f.uvs[c].y);
        }
    }
    // u is continuous between walls: a corner has the same u on both walls (the ring's end
    // aside, a whole number of tiles further)
    let perimeter = 68.0f32;
    let bay = perimeter / (2.0 * (perimeter / (2.0 * 3.2)).round());
    let mut us: Vec<(Vec3, f32)> = Vec::new();
    for f in m.faces.iter().filter(|f| f.material == UPPER) {
        for (c, &v) in f.verts.iter().enumerate() {
            us.push((m.positions[v as usize], f.uvs[c].x));
        }
    }
    for (p, u) in &us {
        for (q, w) in &us {
            if p.distance(*q) < 1e-4 {
                let d = (u - w).abs();
                assert!(d < 1e-3 || ((d * bay) - perimeter).abs() < 1e-2, "u jumps by {d} at {p}");
            }
        }
    }
    // a roof's UVs are its own plane in metres
    for f in m.faces.iter().filter(|f| f.material == ROOF) {
        let a = m.positions[f.verts[0] as usize];
        let b2 = m.positions[f.verts[1] as usize];
        let d_uv = (f.uvs[1] - f.uvs[0]).length() * RoofLook::Tiles.size() as f32;
        assert!((d_uv - a.distance(b2)).abs() < 1e-3);
    }
}

#[test]
fn the_packed_layout_lies_in_the_square_without_overlap() {
    for (what, s) in [("rect gabled", spec(vec![rect()], Shape::Gabled)), ("L hipped", spec(vec![l_shape()], Shape::Hipped)), ("courtyard", spec(courtyard(), Shape::Flat)), ("dome", spec(vec![rect()], Shape::Dome))] {
        let b = build(&s);
        let pad = 8.0 / 2048.0;
        let uvs = uv::packed(&b.mesh, pad);
        for f in &uvs {
            for p in f {
                assert!(p.x >= pad * 0.99 && p.y >= pad * 0.99 && p.x <= 1.0 - pad * 0.99 && p.y <= 1.0 - pad * 0.99, "{what}: {p}");
            }
        }
        let rects = uv::island_rects(&b.mesh, &uvs);
        for i in 0..rects.len() {
            for j in i + 1..rects.len() {
                let (a, c) = (rects[i], rects[j]);
                let apart = a.1.x + pad * 0.5 <= c.0.x || c.1.x + pad * 0.5 <= a.0.x || a.1.y + pad * 0.5 <= c.0.y || c.1.y + pad * 0.5 <= a.0.y;
                assert!(apart, "{what}: islands {i} and {j} overlap: {a:?} {c:?}");
            }
        }
        // the same texels a metre everywhere, and walls upright (v down the wall)
        let mut k: Option<f32> = None;
        for (fi, f) in b.mesh.faces.iter().enumerate() {
            let p0 = b.mesh.positions[f.verts[0] as usize];
            let p1 = b.mesh.positions[f.verts[1] as usize];
            let r = (uvs[fi][1] - uvs[fi][0]).length() / p0.distance(p1);
            match k {
                Some(k) => assert!((r - k).abs() < k * 1e-3, "{what}"),
                None => k = Some(r),
            }
            if b.mesh.face_normal(fi).z.abs() < 1e-3 {
                for (c, &v) in f.verts.iter().enumerate() {
                    for (d, &w) in f.verts.iter().enumerate() {
                        let dz = b.mesh.positions[v as usize].z - b.mesh.positions[w as usize].z;
                        if dz > 0.01 {
                            assert!(uvs[fi][c].y < uvs[fi][d].y, "{what}: a wall upside down");
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn the_same_building_is_made_the_same_way() {
    let s = spec(vec![l_shape()], Shape::Hipped);
    let (a, b) = (build(&s), build(&s));
    assert_eq!(a.mesh, b.mesh);
    assert_eq!(s.key(), s.clone().key());
    let mut t = s.clone();
    t.eaves += 1.0;
    assert_ne!(s.key(), t.key());
    let mut t = s.clone();
    t.wall = [1, 2, 3];
    assert_ne!(s.key(), t.key());
    assert_eq!(uv::packed(&a.mesh, 0.01), uv::packed(&b.mesh, 0.01));
}

#[test]
fn a_footprint_is_cleaned_and_its_courtyard_kept() {
    let origin = DVec2::new(1000.0, 2000.0);
    let outer: Vec<DVec2> = ring(&[(0.0, 0.0), (0.0, 30.0), (30.0, 30.0), (30.0, 15.0), (30.0, 0.0)]).into_iter().map(|p| p + origin).collect();
    let hole: Vec<DVec2> = ring(&[(10.0, 10.0), (20.0, 10.0), (20.0, 20.0), (10.0, 20.0)]).into_iter().map(|p| p + origin).collect();
    let rings = Spec::footprint(&outer, &[hole], origin).unwrap();
    assert_eq!(rings.len(), 2);
    assert_eq!(rings[0].len(), 4, "the straight corner went");
    assert!(poly::area(&rings[0]) > 0.0 && poly::area(&rings[1]) < 0.0);
}

#[test]
fn osm_roof_shapes_are_read() {
    assert_eq!(Shape::from_osm("half-hipped"), Some(Shape::HalfHipped));
    assert_eq!(Shape::from_osm("lean_to"), Some(Shape::Skillion));
    assert_eq!(Shape::from_osm("zigzag"), None);
    assert_eq!(RoofLook::from_osm("roof_tiles"), Some(RoofLook::Tiles));
}

#[test]
fn buildings_are_written_once_and_exported() {
    let dir = std::env::temp_dir().join(format!("om-building-gen-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("content")).unwrap();
    std::fs::create_dir_all(dir.join("omsi")).unwrap();
    let roots = Roots { omsi: dir.join("omsi"), content: dir.join("content") };
    let a = spec(vec![rect()], Shape::Gabled);
    let b = spec(vec![l_shape()], Shape::Hipped);
    let files = make_all(&roots, "My Map", &[a.clone(), b.clone(), a.clone()]);
    assert!(files.iter().all(|f| f.is_some()));
    assert_eq!(files[0], files[2]);
    assert_ne!(files[0], files[1]);
    let rel = files[0].clone().unwrap();
    assert!(rel.starts_with("Sceneryobjects\\openMapper\\Buildings\\My_Map\\B"), "{rel}");
    assert!(is_generated(&rel));
    assert!(crate::editable::is_editable(&roots, &rel));
    let (folder, _) = crate::editable::folder_of(&roots, &rel);
    // no drawn textures: one plain texture of its own, the slot a painted picture goes into
    assert!(folder.join("texture").join(own_texture(&a.key())).is_file());
    // OMSI reads it: its mesh has the building's triangles
    let sco = omsi_scenery::sco::SceneryObject::load(&crate::editable::sco_path(&roots, &rel).unwrap()).unwrap();
    assert_eq!(sco.model.meshes.len(), 1);
    // made again: not written again
    let sco_file = crate::editable::sco_path(&roots, &rel).unwrap();
    let when = std::fs::metadata(&sco_file).unwrap().modified().unwrap();
    assert_eq!(make(&roots, "My Map", &a).unwrap(), rel);
    assert_eq!(std::fs::metadata(&sco_file).unwrap().modified().unwrap(), when);
    // as OBJ with its textures
    let out = dir.join("out");
    std::fs::create_dir_all(&out).unwrap();
    let written = export::export_obj(&roots, &rel, &out.join("house.obj")).unwrap();
    assert!(out.join("house.obj").is_file() && out.join("house.mtl").is_file());
    assert!(written.iter().any(|p| p.extension().is_some_and(|e| e == "png")));
    let mtl = std::fs::read_to_string(out.join("house.mtl")).unwrap();
    assert!(mtl.contains(&format!("map_Kd B{}_atlas.png", a.key())), "{mtl}");
    // it is made on the packed layout with its own texture: painting it needs no copy
    assert!(export::is_packed(&crate::editable::load(&roots, &rel).unwrap(), &rel));
    let own = export::painted_copy(&roots, &rel).unwrap();
    assert_eq!(own, rel, "a made building is its own to paint");
    let written = export::export_uv(&roots, &own, &out.join("house_uv.png")).unwrap();
    assert_eq!(written.len(), 2);
    let layout = image::open(out.join("house_uv.png")).unwrap();
    assert_eq!((layout.width(), layout.height()), (2048, 2048));
    let src = crate::editable::load(&roots, &own).unwrap();
    assert!(export::is_packed(&src, &own));
    assert!(folder.join("texture").join(export::atlas_name(&own)).is_file());
    // a collision mesh, and no night maps (nothing drawn to light)
    let sco_text = std::fs::read_to_string(crate::editable::sco_path(&roots, &rel).unwrap()).unwrap();
    assert!(!sco_text.contains("[matl_nightmap]"), "{sco_text}");
    assert!(sco_text.contains("[collision_mesh]"), "{sco_text}");
    // the baked texture shows the facade (not black) where a wall lies
    let tex = image::open(out.join("house_uv_texture.png")).unwrap().to_rgba8();
    let f = src.model.parts[0].mesh.faces.iter().find(|f| f.verts.len() == 4).unwrap();
    let c = f.uvs.iter().copied().sum::<Vec2>() / 4.0;
    let px = tex.get_pixel((c.x * 2048.0) as u32, (c.y * 2048.0) as u32);
    assert!(px.0[0] as u32 + px.0[1] as u32 + px.0[2] as u32 > 60, "{px:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_plan_building_becomes_a_spec() {
    use crate::mapgen::buildings::HeightFrom;
    let b = BuildingPlan {
        osm_id: 42,
        outline: ring(&[(100.0, 100.0), (120.0, 100.0), (120.0, 110.0), (100.0, 110.0)]),
        holes: Vec::new(),
        height: 6.0,
        roof_height: 3.0,
        levels: 2,
        height_from: HeightFrom::Tags,
        usage: Use::House,
        roof: Shape::Gabled,
        heading: 0.0,
        model: None,
        wall_colour: None,
        roof_colour: Some([200, 0, 0]),
        min_height: 0.0,
        roof_direction: Some(90.0),
        roof_across: false,
        roof_material: String::new(),
    };
    let s = spec_of(&b, 1).unwrap();
    assert_eq!(s.rings[0][0], DVec2::ZERO);
    assert_eq!(s.roof_look, RoofLook::Tiles);
    assert_eq!(s.roof_colour, [204, 4, 4]);
    assert!((s.direction.unwrap() - DVec2::X).length() < 1e-9);
    assert_eq!(spec_of(&b, 1).unwrap().key(), s.key());
    let built = build(&s);
    assert!((top(&built.mesh) - 9.0).abs() < 1e-3);
}

#[test]
fn many_turned_and_odd_footprints_all_close_quickly() {
    let shapes = [rect(), l_shape(), ring(&[(0.0, 0.0), (30.0, 0.0), (30.0, 8.0), (19.0, 8.0), (19.0, 25.0), (11.0, 25.0), (11.0, 8.0), (0.0, 8.0)]), ring(&[(0.0, 0.0), (25.0, 3.0), (22.0, 14.0), (2.0, 11.0)]), ring(&[(0.0, 0.0), (12.0, 0.0), (17.0, 6.0), (12.0, 12.0), (0.0, 12.0), (-5.0, 6.0)])];
    let started = std::time::Instant::now();
    let mut n = 0;
    for (k, base) in shapes.iter().enumerate() {
        for step in 0..24 {
            let rot = DVec2::from_angle(step as f64 * 0.27 + k as f64);
            let r: Vec<DVec2> = base.iter().map(|p| rot.rotate(*p) + DVec2::new(3.7, -1.3)).collect();
            for shape in [Shape::Hipped, Shape::Gabled, Shape::Flat, Shape::HalfHipped] {
                check(&spec(vec![r.clone()], shape), &format!("shape {k} turn {step} {shape:?}"));
                n += 1;
            }
        }
    }
    let per = started.elapsed().as_secs_f64() / n as f64;
    // (thousands of buildings in a generation: well under a few milliseconds each)
    assert!(per < 0.02, "{per} s a building");
}


#[test]
fn a_half_hipped_roof_fits_any_convex_footprint() {
    // a house with its corners cut off (8 corners), and a pentagon
    let cut = vec![DVec2::new(1.0, 0.0), DVec2::new(15.0, 0.0), DVec2::new(16.0, 1.0), DVec2::new(16.0, 9.0), DVec2::new(15.0, 10.0), DVec2::new(1.0, 10.0), DVec2::new(0.0, 9.0), DVec2::new(0.0, 1.0)];
    let penta = vec![DVec2::new(0.0, 0.0), DVec2::new(14.0, 0.0), DVec2::new(16.0, 5.0), DVec2::new(14.0, 10.0), DVec2::new(0.0, 10.0)];
    for (what, ring) in [("cut corners", cut), ("pentagon", penta)] {
        let b = check(&spec(vec![ring], Shape::HalfHipped), what);
        assert_eq!(b.shape, Shape::HalfHipped, "{what}");
        assert!((top(&b.mesh) - 13.0).abs() < 1e-3, "{what}: {}", top(&b.mesh));
    }
}
