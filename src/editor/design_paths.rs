//! The design's footpaths laid on the map, each kind with a path type of its own made for it
//! (a low flat strip of its width, no kerbs: paving for footways and pedestrian streets,
//! asphalt for cycleways, gravel for park paths, slabs for steps). Called by `build_design`
//! once the streets and junctions are down.
//!
//! The strips lie a few centimetres up, under the streets' roadways and sidewalks, so a path
//! cut at a street's band and run on under it meets the sidewalk's edge with no gap. Where
//! paths meet or cross, the wider (then the longer) one lies a little higher and covers the
//! other's end: no overlapping corners show.

use std::fmt::Write as _;

use super::*;
use openmapper_roadnet as rn;
use super::design_build::DesignReport;

/// The look a path is laid with.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Look {
    Paving,
    Asphalt,
    Gravel,
    Slabs,
}

impl Look {
    fn of(kind: rn::topo::Kind) -> Look {
        use rn::topo::Kind;
        match kind {
            Kind::Cycleway => Look::Asphalt,
            Kind::Path => Look::Gravel,
            Kind::Steps => Look::Slabs,
            _ => Look::Paving,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Look::Paving => "paving",
            Look::Asphalt => "asphalt",
            Look::Gravel => "gravel",
            Look::Slabs => "slabs",
        }
    }

    /// Metres one repeat of the texture covers (across and along).
    fn repeat(self) -> f64 {
        match self {
            Look::Paving => 2.0,
            Look::Asphalt => 5.0,
            Look::Gravel => 3.0,
            Look::Slabs => 3.0,
        }
    }
}

/// The strips' heights over the ground: the lowest, and the step between levels (m). The
/// highest stays under a roadway (0.10 m).
const BASE_H: f64 = 0.03;
const STEP_H: f64 = 0.012;
const LEVELS: usize = 4;
/// The bevel each side, down to the ground (m).
const BEVEL: f64 = 0.15;

/// A texture of the installation's Texture folder whose name has one of `words` and that can
/// be read.
fn find_texture(dir: &std::path::Path, words: &[&str]) -> Option<std::path::PathBuf> {
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| {
        let n = p.file_name().map(|f| f.to_string_lossy().to_lowercase()).unwrap_or_default();
        let ext_ok = [".bmp", ".dds", ".jpg", ".png", ".tga"].iter().any(|e| n.ends_with(e));
        ext_ok && words.iter().any(|w| n.contains(w))
    }).collect();
    found.sort();
    found.into_iter().find(|p| image::open(p).is_ok())
}

/// The `.sli` text of a path strip `width` m wide, `h` m up, in `tex`.
fn path_sli(name: &str, tex: &str, width: f64, h: f64, repeat: f64) -> String {
    let hw = width * 0.5;
    let num = |v: f64| format!("{v:.3}");
    let mut s = format!("File created with openMapper\n\n[friendlyname]\n{name}\n\n");
    let _ = write!(s, "[heightprofile]\n{}\n{}\n{}\n{}\n\n", num(-hw), num(hw), num(h), num(h));
    let _ = write!(s, "[texture]\n{tex}\n\n");
    let v = 1.0 / repeat;
    let u = |x: f64| (x + hw + BEVEL) / repeat;
    let mut profile = |a: (f64, f64), b: (f64, f64)| {
        let _ = write!(s, "[profile]\n0\n\n");
        for (x, y) in [a, b] {
            let _ = write!(s, "[profilepnt]\n{}\n{}\n{}\n{}\n\n", num(x), num(y), num(u(x)), num(v));
        }
    };
    let low = -0.02;
    profile((-hw - BEVEL, low), (-hw, h));
    profile((-hw, h), (hw, h));
    profile((hw, h), (hw + BEVEL, low));
    // (people walk it both ways)
    let _ = write!(s, "[path]\n1\n0.000\n{}\n{}\n2\n\n", num(h), num(width * 0.4));
    s
}

/// Write a path type into the content folder (with its texture); its relative path.
fn write_path_type(content: &std::path::Path, stem: &str, tex: &std::path::Path, width: f64, h: f64, repeat: f64) -> anyhow::Result<String> {
    let dir = content.join("Splines").join("openMapper");
    let tex_dir = dir.join("texture");
    std::fs::create_dir_all(&tex_dir)?;
    let tname = tex.file_name().ok_or_else(|| anyhow::anyhow!("no texture"))?;
    if tex.parent() != Some(tex_dir.as_path()) && !tex_dir.join(tname).is_file() {
        std::fs::copy(tex, tex_dir.join(tname))?;
        for ext in ["cfg", "surf"] {
            let side = std::path::PathBuf::from(format!("{}.{ext}", tex.display()));
            if side.is_file() {
                std::fs::copy(&side, tex_dir.join(format!("{}.{ext}", tname.to_string_lossy())))?;
            }
        }
    }
    let text = path_sli(stem, &tname.to_string_lossy(), width, h, repeat);
    crate::doc::safe::write_atomic(&dir.join(format!("{stem}.sli")), &omsi_cfg::encode_text(&text.replace('\n', "\r\n")))?;
    Ok(format!("Splines\\openMapper\\{stem}.sli"))
}

/// The shortest distance between two polylines.
fn line_gap(a: &[DVec2], b: &[DVec2]) -> f64 {
    let mut best = f64::INFINITY;
    for s in a.windows(2) {
        for t in b.windows(2) {
            if rn::geom::seg_cross(s[0], s[1], t[0], t[1]).is_some() {
                return 0.0;
            }
            best = best
                .min(rn::geom::dist_to_segment(s[0], t[0], t[1]))
                .min(rn::geom::dist_to_segment(s[1], t[0], t[1]))
                .min(rn::geom::dist_to_segment(t[0], s[0], s[1]))
                .min(rn::geom::dist_to_segment(t[1], s[0], s[1]));
        }
    }
    best
}

/// Each path's level (0..LEVELS): a path lies under every wider path it touches, and under
/// one as wide that it ends on the side of (else under the longer).
fn levels(paths: &[&rn::design::DPath]) -> Vec<usize> {
    let n = paths.len();
    let boxes: Vec<rn::geom::Bbox> = paths.iter().map(|p| rn::geom::Bbox::of(&p.pts).grow(p.width)).collect();
    let lens: Vec<f64> = paths.iter().map(|p| rn::geom::length(&p.pts)).collect();
    // (a path branching off another lies under it: the one going through shows whole. An end
    // lying on another path branches off it unless some path there goes on straight from it)
    let end_of = |i: usize, at_end: bool| -> (DVec2, DVec2) {
        let p = &paths[i].pts;
        let (a, b) = if at_end { (p[p.len() - 2], p[p.len() - 1]) } else { (p[1], p[0]) };
        (b, (b - a).normalize_or(DVec2::Y))
    };
    let side_ends: Vec<usize> = (0..n).map(|i| {
        [false, true].into_iter().filter(|&e| {
            let (q, d) = end_of(i, e);
            let on: Vec<usize> = (0..n).filter(|&j| j != i && boxes[j].contains(q) && rn::geom::dist_to_line(&paths[j].pts, q) < paths[j].width * 0.5 + 0.1).collect();
            !on.is_empty() && !on.iter().any(|&j| [false, true].into_iter().any(|f| {
                let (qj, dj) = end_of(j, f);
                (qj - q).length() < paths[i].width.max(paths[j].width) * 1.5 && dj.dot(d) < -0.9
            }))
        }).count()
    }).collect();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| paths[b].width.total_cmp(&paths[a].width).then(side_ends[a].cmp(&side_ends[b])).then(lens[b].total_cmp(&lens[a])));
    let mut level: Vec<Option<usize>> = vec![None; n];
    for &i in &order {
        let mut l = LEVELS - 1;
        for j in 0..n {
            let Some(lj) = level[j] else { continue };
            if boxes[i].overlaps(&boxes[j]) && line_gap(&paths[i].pts, &paths[j].pts) < (paths[i].width + paths[j].width) * 0.5 + BEVEL {
                l = l.min(lj.saturating_sub(1));
            }
        }
        level[i] = Some(l);
    }
    level.into_iter().map(|l| l.unwrap_or(0)).collect()
}

impl Editor {
    pub(super) fn lay_design_paths(&mut self, assets: &mut Assets, d: &rn::Design, looks: &DesignLooks, rep: &mut DesignReport) {
        // (no path look: the paths were not asked for)
        if looks.path.is_empty() {
            return;
        }
        let Some(content) = self.content_dir.clone() else { return };
        let inside = |doc: &Document, p: DVec2| doc.tiles.contains_key(&tile_of(p));
        // the textures: the installation's own, by name, where it has them
        let tex_dir = looks.paving.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let gravel = looks.gravel.clone().or_else(|| find_texture(&tex_dir, &["kies", "schotter", "gravel", "splitt"]));
        let slabs = looks.concrete.clone().or_else(|| find_texture(&tex_dir, &["betonplatten", "beton", "concrete", "platten"]));
        let tex_of = |l: Look| -> (std::path::PathBuf, f64) {
            match l {
                Look::Paving => (looks.paving.clone(), l.repeat()),
                Look::Asphalt => (looks.asphalt.clone(), l.repeat()),
                Look::Gravel => gravel.clone().map(|t| (t, l.repeat())).unwrap_or((looks.asphalt.clone(), Look::Asphalt.repeat())),
                Look::Slabs => slabs.clone().map(|t| (t, l.repeat())).unwrap_or((looks.paving.clone(), Look::Paving.repeat())),
            }
        };
        let laid: Vec<&rn::design::DPath> = d.paths.iter().filter(|p| !p.bridge && !p.tunnel && p.layer == 0).collect();
        let lv = levels(&laid);
        let mut types: std::collections::HashMap<(Look, i64, usize), Option<String>> = Default::default();
        let mut path_ends: Vec<(DVec2, (TileKey, i64, bool))> = Vec::new();
        for (p, &level) in laid.iter().zip(&lv) {
            let look = Look::of(p.kind);
            let width = p.width.clamp(1.0, 6.0);
            let key = (look, (width * 10.0).round() as i64, level);
            let rel = types.entry(key).or_insert_with(|| {
                let (tex, repeat) = tex_of(look);
                let stem = format!("om_path_{}_{}_{}", look.name(), key.1, level);
                match write_path_type(&content, &stem, &tex, width, BASE_H + STEP_H * level as f64, repeat) {
                    Ok(rel) => assets.spline_wait(&rel, 10_000).map(|_| rel),
                    Err(e) => {
                        rep.problems.push(format!("path type {stem}: {e}"));
                        None
                    }
                }
            }).clone();
            let Some(rel) = rel else { continue };
            let segs = rn::align::fit(&p.pts, None, None, rn::align::Fit::for_class(3, width));
            let segs: Vec<Seg> = segs.iter().map(|g| Seg { start: g.start, heading: g.heading, length: g.length, radius: g.radius }).collect();
            let Some(doc) = self.doc.as_ref() else { break };
            for run in clipped_runs(&segs, 0.75, |q| inside(doc, q)) {
                let Some(doc) = self.doc.as_ref() else { break };
                let pieces = roads::split(&run, 50.0);
                let (q0, q1) = (pieces[0].start, pieces.last().unwrap().end());
                let (z0, z1) = (doc.ground(q0), doc.ground(q1));
                let start = Anchor { pos: DVec3::new(q0.x, q0.y, z0), heading: pieces[0].heading, ..Default::default() };
                if let Some(made) = self.lay_road(assets, &rel, &pieces, z0, z1, start, None, width * 0.5 + BEVEL) {
                    rep.paths += 1;
                    let (f, l) = (made[0], made[made.len() - 1]);
                    path_ends.push((q0, (f.0, f.1, false)));
                    path_ends.push((q1, (l.0, l.1, true)));
                }
            }
        }
        // (two ends at one point: one path goes on into the other, for the people walking it)
        path_ends.sort_by(|a, b| (a.0.x, a.0.y).partial_cmp(&(b.0.x, b.0.y)).unwrap_or(std::cmp::Ordering::Equal));
        let mut used = vec![false; path_ends.len()];
        for i in 0..path_ends.len() {
            if used[i] {
                continue;
            }
            let group: Vec<usize> = (i..path_ends.len()).filter(|&k| !used[k] && (path_ends[k].0 - path_ends[i].0).length() < 0.1).collect();
            for &k in &group {
                used[k] = true;
            }
            let e: Vec<(TileKey, i64, bool)> = group.iter().map(|&k| path_ends[k].1).collect();
            if e.len() == 2 {
                if let Some(doc) = self.doc.as_mut() {
                    crate::cjunction::map::link(doc, (e[0].0, e[0].1), e[0].2, e[1].1);
                    crate::cjunction::map::link(doc, (e[1].0, e[1].1), e[1].2, e[0].1);
                }
            }
        }
    }
}
