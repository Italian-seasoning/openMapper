//! A building's UV maps.
//!
//! - Tiled (the default, what the made objects carry): walls in real metres, u running on
//!   round each ring without a jump (the ring's length a whole number of window bays), v one
//!   storey per picture, so a facade texture repeats per floor and per bay; roofs projected
//!   onto their own plane, rows of tiles level along the eaves.
//! - Packed (for painting one picture per building): each wall and each roof plane an upright
//!   island of its own, laid out without overlap in the square with a margin, all at the same
//!   texels a metre.
//!
//! UVs are Direct3D's (v runs down the picture), as OMSI reads them.

use glam::{Vec2, Vec3};
use openmapper_mesh::Mesh;

/// The picture's right and down on a face of normal `n`: right runs level along it (along
/// the wall as one looks at it from outside, along the eaves), down runs down its slope
/// (straight down a wall; south on a flat roof, north up in the picture).
pub fn frame(n: Vec3) -> (Vec3, Vec3) {
    let level = Vec3::new(-n.y, n.x, 0.0);
    let u = if level.length_squared() > 1e-6 { level.normalize() } else { Vec3::X };
    let v = u.cross(n).normalize_or(Vec3::NEG_Y);
    (u, v)
}

/// A point projected into a face's frame, in units of `size` metres.
pub fn project(p: Vec3, n: Vec3, size: f32) -> Vec2 {
    let (u, v) = frame(n);
    Vec2::new(p.dot(u), p.dot(v)) / size
}

/// The islands of the packed layout: faces joined over shared edges where they lie in one
/// plane (a wall's bands and gable, a roof plane's pieces).
pub fn islands(mesh: &Mesh) -> Vec<Vec<usize>> {
    let normals: Vec<Vec3> = (0..mesh.faces.len()).map(|f| mesh.face_normal(f)).collect();
    let offset = |f: usize| normals[f].dot(mesh.positions[mesh.faces[f].verts[0] as usize]);
    let mut parent: Vec<usize> = (0..mesh.faces.len()).collect();
    fn root(p: &mut [usize], mut i: usize) -> usize {
        while p[i] != i {
            p[i] = p[p[i]];
            i = p[i];
        }
        i
    }
    let mut ef = mesh.edge_faces().into_iter().collect::<Vec<_>>();
    ef.sort_by_key(|e| e.0);
    for (_, faces) in ef {
        for i in 0..faces.len() {
            for j in i + 1..faces.len() {
                let (a, b) = (faces[i], faces[j]);
                if normals[a].dot(normals[b]) > 0.9999 && (offset(a) - offset(b)).abs() < 1e-3 {
                    let (ra, rb) = (root(&mut parent, a), root(&mut parent, b));
                    if ra != rb {
                        parent[ra.max(rb)] = ra.min(rb);
                    }
                }
            }
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut slot = vec![usize::MAX; mesh.faces.len()];
    for f in 0..mesh.faces.len() {
        let r = root(&mut parent, f);
        if slot[r] == usize::MAX {
            slot[r] = groups.len();
            groups.push(Vec::new());
        }
        groups[slot[r]].push(f);
    }
    groups
}

/// Rectangles (metres) laid out in rows, tallest first, `scale` square units a metre, `pad`
/// apart and from the square's edges; where each goes, or None if they do not fit.
fn shelves(sizes: &[Vec2], order: &[usize], scale: f32, pad: f32) -> Option<Vec<Vec2>> {
    let mut at = vec![Vec2::ZERO; sizes.len()];
    let (mut x, mut y, mut row) = (pad, pad, 0.0f32);
    for &i in order {
        let s = sizes[i] * scale;
        if s.x + 2.0 * pad > 1.0 {
            return None;
        }
        if x + s.x + pad > 1.0 {
            x = pad;
            y += row + pad;
            row = 0.0;
        }
        at[i] = Vec2::new(x, y);
        x += s.x + pad;
        row = row.max(s.y);
    }
    (y + row + pad <= 1.0).then_some(at)
}

/// The packed layout: a UV for each corner of each face, every island upright in its own
/// place in 0..1, `pad` (square units) round each, all at the same scale, as large as fits.
pub fn packed(mesh: &Mesh, pad: f32) -> Vec<Vec<Vec2>> {
    let groups = islands(mesh);
    let mut uvs: Vec<Vec<Vec2>> = mesh.faces.iter().map(|f| vec![Vec2::ZERO; f.verts.len()]).collect();
    let mut sizes = Vec::with_capacity(groups.len());
    let mut lows = Vec::with_capacity(groups.len());
    for g in &groups {
        let n = mesh.face_normal(g[0]);
        let (mut lo, mut hi) = (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN));
        for &f in g {
            for (c, &v) in mesh.faces[f].verts.iter().enumerate() {
                let q = project(mesh.positions[v as usize], n, 1.0);
                uvs[f][c] = q;
                lo = lo.min(q);
                hi = hi.max(q);
            }
        }
        sizes.push((hi - lo).max(Vec2::splat(1e-3)));
        lows.push(lo);
    }
    if groups.is_empty() {
        return uvs;
    }
    let mut order: Vec<usize> = (0..groups.len()).collect();
    // (tallest first; a building's walls are mostly as tall as each other and keep their order
    // round it, so neighbouring walls lie side by side)
    order.sort_by(|&a, &b| sizes[b].y.total_cmp(&sizes[a].y).then(a.cmp(&b)));
    // the largest scale that fits, found by halving
    let biggest = sizes.iter().fold(0.0f32, |m, s| m.max(s.x).max(s.y));
    let area: f32 = sizes.iter().map(|s| s.x * s.y).sum();
    let mut hi = ((1.0 - 2.0 * pad) / biggest).min(1.0 / area.sqrt());
    let mut lo = 0.0f32;
    let mut best = shelves(&sizes, &order, hi, pad).map(|at| (hi, at));
    if best.is_none() {
        for _ in 0..32 {
            let mid = (lo + hi) * 0.5;
            match shelves(&sizes, &order, mid, pad) {
                Some(at) => {
                    best = Some((mid, at));
                    lo = mid;
                }
                None => hi = mid,
            }
        }
    }
    let (scale, at) = best.unwrap_or_else(|| {
        let s = 1e-4;
        (s, shelves(&sizes, &order, s, 0.0).unwrap_or_else(|| vec![Vec2::ZERO; sizes.len()]))
    });
    for (gi, g) in groups.iter().enumerate() {
        for &f in g {
            for uv in &mut uvs[f] {
                *uv = at[gi] + (*uv - lows[gi]) * scale;
            }
        }
    }
    uvs
}

/// The islands' rectangles in a packed layout (for checks).
#[cfg(test)]
pub fn island_rects(mesh: &Mesh, uvs: &[Vec<Vec2>]) -> Vec<(Vec2, Vec2)> {
    islands(mesh)
        .iter()
        .map(|g| {
            g.iter().flat_map(|&f| uvs[f].iter()).fold((Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
        })
        .collect()
}
