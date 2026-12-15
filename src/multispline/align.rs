//! Splines already on the map made parallel to one of them, the reference: each other chain of
//! the selection is laid again beside it as its parallel curve, over the stretch of it the
//! chain ran along, at its own distance, at steps, or with the gaps between them made equal.
//! A chain keeps its type, the way it runs and its links to what lies beyond it.

use std::collections::HashSet;

use glam::DVec2;
use omsi_geometry::SplineCurve;
use omsi_map::MapSpline;

use super::geom::{self, Way};
use super::Between;
use crate::doc::{tile_of, tile_origin, Document, Sel, TileKey};
use crate::i18n::tr;

/// Where the chains go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Spacing {
    /// Each at the distance it is now (only made exactly parallel).
    #[default]
    Keep,
    /// On each side, one after another at `step` from the reference and from each other.
    Step,
    /// The farthest on each side stays; those between are spread at equal gaps.
    Equal,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub spacing: Spacing,
    pub step: f64,
    pub between: Between,
    /// The chains take the reference's heights (and its banking); else each keeps how far
    /// above or below it it lies.
    pub heights: bool,
}

impl Default for Params {
    fn default() -> Self {
        Params { spacing: Spacing::Keep, step: 1.0, between: Between::Edges, heights: true }
    }
}

/// A chain laid again: its splines as they were (in the order it runs, each with whether it
/// runs against that order) and the splines in their place (world coordinates, in the order
/// it runs; IDCodes and links are `apply`'s).
#[derive(Debug, Clone)]
pub struct Moved {
    pub old: Vec<(TileKey, i64, bool)>,
    pub new: Vec<MapSpline>,
    /// Metres right of the reference (the way its chain runs).
    pub offset: f64,
}

/// Where each chain goes, metres right of the reference: `current` is where each lies now,
/// `halves` each one's half width and `ref_half` the reference's.
pub fn targets(current: &[f64], halves: &[f64], ref_half: f64, p: &Params) -> Result<Vec<f64>, &'static str> {
    let mut out = current.to_vec();
    if p.spacing == Spacing::Keep {
        return Ok(out);
    }
    for sign in [1.0, -1.0] {
        // (nearest first)
        let mut side: Vec<usize> = (0..current.len()).filter(|&i| current[i] * sign > 0.0).collect();
        side.sort_by(|&a, &b| (current[a] * sign).total_cmp(&(current[b] * sign)));
        let Some(&far) = side.last() else { continue };
        let gap = match p.spacing {
            Spacing::Step => p.step,
            _ => {
                let n = side.len() as f64;
                let reach = current[far] * sign;
                match p.between {
                    Between::Centres => reach / n,
                    Between::Edges => {
                        let inside: f64 = side[..side.len() - 1].iter().map(|&i| halves[i] * 2.0).sum();
                        let g = (reach - ref_half - halves[far] - inside) / n;
                        if g < 0.0 {
                            return Err(tr("No room between the reference and the farthest spline for those between", "Между опорным и самым дальним сплайном нет места для тех, что между ними"));
                        }
                        g
                    }
                }
            }
        };
        let (mut at, mut prev) = (0.0, ref_half);
        for &i in &side {
            at += match p.between {
                Between::Centres => gap,
                Between::Edges => prev + gap + halves[i],
            };
            prev = halves[i];
            out[i] = at * sign;
        }
    }
    Ok(out)
}

/// A chain's splines in the order it runs, each turned that way (a spline laid against it
/// read from its end).
fn curves_of(doc: &Document, steps: &[(TileKey, i64, bool)]) -> Vec<SplineCurve> {
    steps
        .iter()
        .filter_map(|&(k, id, rev)| {
            let s = doc.spline(k, id)?;
            let org = tile_origin(k);
            Some(if rev { SplineCurve::from_map(&crate::reshape::reversed(s, org, 0.0), org) } else { SplineCurve::from_map(s, org) })
        })
        .collect()
}

/// How a chain lies by the way: along it from where it starts to where it ends, how far right
/// of it on average, and how far above it (the way's banking carried out to it).
fn seen(way: &Way, curves: &[SplineCurve]) -> (f64, f64, f64, f64) {
    let (mut side, mut dz, mut n) = (0.0_f64, 0.0_f64, 0.0_f64);
    for c in curves {
        let k = (c.length / 2.0).ceil().max(1.0) as usize;
        for i in 0..=k {
            let p = c.point_at(c.length * i as f64 / k as f64);
            let (s, lat) = way.project(p.truncate());
            let st = way.at(s);
            side += lat;
            dz += p.z - (st.z - lat * st.cant / 100.0);
            n += 1.0;
        }
    }
    let a = way.project(curves[0].point_at(0.0).truncate()).0;
    let b = way.project(curves[curves.len() - 1].end_point().truncate()).0;
    (a, b, side / n.max(1.0), dz / n.max(1.0))
}

/// The splines of a chain at `off` beside the way from `a` to `b` along it (run back from `a`
/// to `b` when `b` comes first), made from `template` (the chain's first spline), `dz` above
/// the way's heights. None where a bend is too tight for that side.
fn laid(way: &Way, a: f64, b: f64, off: f64, dz: f64, template: &MapSpline, last: &MapSpline) -> Option<Vec<MapSpline>> {
    let mut out = Vec::new();
    for (seg, sa, sb) in way.stretch(a.min(b), a.max(b)) {
        let row = geom::offset(&seg, off)?;
        // (heights at the row: the way's, lowered by its banking that far to the right)
        let za = sa.z - off * sa.cant / 100.0 + dz;
        let zb = sb.z - off * sb.cant / 100.0 + dz;
        // (a rise per metre of the way is less per metre of a longer outer arc; a banking that
        // changes along the way lifts the row as it goes)
        let f = seg.length / row.length.max(1e-6);
        let dcant = (sb.cant - sa.cant) / seg.length.max(1e-6);
        out.push(MapSpline {
            pos: [row.start.x, row.start.y, za],
            heading: crate::roads::norm_deg(row.heading),
            length: row.length,
            radius: row.radius,
            grad_start: (sa.slope - off * dcant / 100.0) * f * 100.0,
            grad_end: (sb.slope - off * dcant / 100.0) * f * 100.0,
            delta_h: Some(zb - za),
            is_h: true,
            cant_start: sa.cant,
            cant_end: sb.cant,
            skew_start: 0.0,
            skew_end: 0.0,
            ..template.clone()
        });
    }
    if b < a {
        out = out.iter().rev().map(|s| crate::reshape::reversed(s, DVec2::ZERO, 0.0)).collect();
    }
    // textures and the chain run on from where the chain's first spline had them; the cut
    // of its two outer ends is kept
    let mut acc = 0.0;
    let n = out.len();
    for (i, s) in out.iter_mut().enumerate() {
        s.tex_offset = template.tex_offset + acc;
        s.map_chain_offset = template.map_chain_offset.map(|o| o + acc);
        s.skew_start = if i == 0 { template.skew_start } else { 0.0 };
        s.skew_end = if i + 1 == n { last.skew_end } else { 0.0 };
        acc += s.length;
    }
    Some(out)
}

/// The selected chains but the one with `reference` in it, laid again parallel to that one.
/// `half` gives a spline type's half width.
pub fn plan(doc: &Document, sels: &[Sel], reference: (TileKey, i64), half: &dyn Fn(&str) -> f64, p: &Params) -> Result<Vec<Moved>, &'static str> {
    let chains = crate::rows::chains(doc, sels);
    let to_steps = |c: &Vec<crate::rows::Step>| -> Vec<(TileKey, i64, bool)> { c.iter().map(|s| (s.key, s.id, s.reversed)).collect() };
    let Some(r) = chains.iter().position(|c| c.iter().any(|s| s.id == reference.1)) else {
        return Err(tr("The reference spline is not selected", "Опорный сплайн не выделен"));
    };
    if chains.len() < 2 {
        return Err(tr("Select the reference and at least one other road that is not linked to it", "Выделите опорную дорогу и хотя бы одну другую, не связанную с ней"));
    }
    let Some(way) = Way::new(curves_of(doc, &to_steps(&chains[r]))) else { return Err(tr("The reference spline is not selected", "Опорный сплайн не выделен")) };
    let file_of = |k: TileKey, id: i64| doc.spline(k, id).map(|s| s.file.clone()).unwrap_or_default();
    let ref_half = half(&file_of(reference.0, reference.1));
    let mut others = Vec::new();
    for (i, c) in chains.iter().enumerate() {
        if i == r {
            continue;
        }
        let mut steps = to_steps(c);
        // (it keeps the way most of its splines run)
        if steps.iter().filter(|s| s.2).count() * 2 > steps.len() {
            steps = steps.iter().rev().map(|&(k, id, rev)| (k, id, !rev)).collect();
        }
        let curves = curves_of(doc, &steps);
        if curves.is_empty() {
            continue;
        }
        let (a, b, side, dz) = seen(&way, &curves);
        if side.abs() < 0.05 {
            return Err(tr("A selected spline lies on the reference: move it to one side first", "Выделенный сплайн лежит на опорном: сначала сдвиньте его в сторону"));
        }
        if (b - a).abs() < 0.5 {
            return Err(tr("A selected spline runs across the reference, not along it", "Выделенный сплайн идёт поперёк опорного, а не вдоль"));
        }
        others.push((steps, a, b, side, dz));
    }
    let current: Vec<f64> = others.iter().map(|o| o.3).collect();
    let halves: Vec<f64> = others.iter().map(|o| half(&file_of(o.0[0].0, o.0[0].1))).collect();
    let to = targets(&current, &halves, ref_half, p)?;
    let mut out = Vec::new();
    for ((steps, a, b, _, dz), off) in others.into_iter().zip(to) {
        let template = doc.spline(steps[0].0, steps[0].1).cloned().unwrap_or_default();
        let last = steps.last().and_then(|s| doc.spline(s.0, s.1)).cloned().unwrap_or_default();
        // (the template turned the way the chain runs: its cut ends and textures as there)
        let template = if steps[0].2 { crate::reshape::reversed(&template, DVec2::ZERO, template.tex_offset) } else { template };
        let last = if steps[steps.len() - 1].2 { crate::reshape::reversed(&last, DVec2::ZERO, 0.0) } else { last };
        let dz = if p.heights { 0.0 } else { dz };
        let new = laid(&way, a, b, off, dz, &template, &last).ok_or(tr("A bend of the reference is too tight for a spline that far on its inner side", "Поворот опорного сплайна слишком крутой для сплайна так далеко с внутренней стороны"))?;
        out.push(Moved { old: steps, new, offset: off });
    }
    Ok(out)
}

/// Put a chain laid again into the map: its splines keep their IDCodes where there are as
/// many new ones (a spline that stays on its tile stays in its place in the tile, and with it
/// the rows on it), the rest are taken out or added, and what lay beyond its two ends is
/// linked to it again. The splines it is made of now.
pub fn apply(doc: &mut Document, m: &Moved) -> Result<Vec<(TileKey, i64)>, &'static str> {
    // (each new spline's tile, all of them on the map before anything changes)
    let mut keys = Vec::new();
    for s in &m.new {
        let start = DVec2::new(s.pos[0], s.pos[1]);
        let mut k = tile_of(start);
        if !doc.tiles.contains_key(&k) {
            k = tile_of(start + crate::roads::dir(s.heading) * (s.length * 0.5).min(0.5));
        }
        if !doc.tiles.contains_key(&k) {
            return Err(tr("The spline would leave the map: add tiles there first", "Сплайн вышел бы за карту: сначала добавьте тайлы"));
        }
        keys.push(k);
    }
    let old_ids: HashSet<i64> = m.old.iter().map(|o| o.1).collect();
    // what lies beyond the chain's two ends, and which of its links holds it
    let outside = |doc: &Document, (k, id, rev): (TileKey, i64, bool), at_end: bool| -> Option<(i64, bool)> {
        let s = doc.spline(k, id)?;
        let n = if at_end != rev { s.next_id } else { s.prev_id };
        if n == 0 || old_ids.contains(&n) {
            return None;
        }
        let (_, ns) = doc.find_spline(n)?;
        Some((n, ns.next_id == id))
    };
    let back = outside(doc, m.old[0], false);
    let ahead = outside(doc, m.old[m.old.len() - 1], true);
    let ids: Vec<i64> = (0..m.new.len()).map(|i| m.old.get(i).map(|o| o.1).unwrap_or_else(|| doc.new_id())).collect();
    // the old splines that cannot be changed in place go (and those past the new ones' count)
    for (i, &(k, id, _)) in m.old.iter().enumerate() {
        if keys.get(i) != Some(&k) {
            doc.delete_spline(k, id);
        }
    }
    let n = m.new.len();
    for (i, s) in m.new.iter().enumerate() {
        let k = keys[i];
        let org = tile_origin(k);
        let s = MapSpline {
            id: ids[i],
            prev_id: if i == 0 { back.map(|b| b.0).unwrap_or(0) } else { ids[i - 1] },
            next_id: if i + 1 == n { ahead.map(|a| a.0).unwrap_or(0) } else { ids[i + 1] },
            pos: [s.pos[0] - org.x, s.pos[1] - org.y, s.pos[2]],
            deleted: false,
            ..s.clone()
        };
        let t = doc.tiles.get_mut(&k).unwrap();
        match m.old.get(i).filter(|o| o.0 == k).and_then(|o| t.tile.splines.iter().position(|x| x.id == o.1 && !x.deleted)) {
            Some(idx) => t.tile.splines[idx] = s,
            None => t.tile.splines.push(s),
        }
        t.touch_content();
    }
    // what lay beyond is linked to the new ends (a delete above may have let go of it)
    for (link, mine, was) in [(back, ids[0], m.old[0].1), (ahead, ids[n - 1], m.old[m.old.len() - 1].1)] {
        let Some((other, by_next)) = link else { continue };
        let Some((ok, _)) = doc.find_spline(other) else { continue };
        let t = doc.tiles.get_mut(&ok).unwrap();
        if let Some(o) = t.tile.splines.iter_mut().find(|o| o.id == other && !o.deleted) {
            if by_next && (o.next_id == was || o.next_id == 0) {
                o.next_id = mine;
            } else if !by_next && (o.prev_id == was || o.prev_id == 0) {
                o.prev_id = mine;
            }
        }
        t.touch_content();
    }
    Ok(ids.iter().zip(&keys).map(|(id, k)| (*k, *id)).collect())
}
