//! The road network designer's design (`openmapper_roadnet`, `docs/roadnet.md`) laid on the
//! map as it is, in one undo step: every street's type made from its cross-section, every
//! street laid along its designed axis from one junction arm's end to the other's, every
//! junction and roundabout written as a junction object (`cjunction`) on the arms the design
//! gives, footpaths, mid-block zebras. Nothing is searched for, snapped, cut back or bent: the
//! design already fits together; what does not lay is reported.

use super::*;
use crate::road_maker::{MarkStyle, Marking, RoadSpec, WHITE, YELLOW};
use openmapper_roadnet as rn;
use rn::section::{Line, Median, Section, Surface};

/// The pictures the road types are made with (files of the installation).
#[derive(Clone, Debug, Default)]
pub struct DesignLooks {
    pub asphalt: std::path::PathBuf,
    /// The footways' paving.
    pub paving: std::path::PathBuf,
    pub grass: Option<std::path::PathBuf>,
    pub sett: Option<std::path::PathBuf>,
    pub gravel: Option<std::path::PathBuf>,
    pub concrete: Option<std::path::PathBuf>,
    /// The path spline footpaths are laid with (empty: none).
    pub path: String,
}

/// What laying the design made.
#[derive(Default)]
pub struct DesignReport {
    pub streets: usize,
    pub pieces: usize,
    pub junctions: usize,
    pub rings: usize,
    pub paths: usize,
    pub zebras: usize,
    /// Dead ends rounded off.
    pub ends: usize,
    /// Road types made (one per distinct cross-section).
    pub types: usize,
    pub problems: Vec<String>,
    /// The junctions' paving, for keeping trees off it.
    pub cover: PlateCover,
}

/// Every picture the streets' types are made with: the generator's own (`DesignLooks`) and
/// what more the installation has for the surfaces the design asks for, and the footway
/// pictures made from them (the stock footway's kerb, another paving).
#[derive(Clone, Debug, Default)]
pub(crate) struct Looks {
    pub base: DesignLooks,
    /// Concrete slabs, gravel, dirt, block paving (roadways); cobbles.
    pub slabs: Option<std::path::PathBuf>,
    pub gravel: Option<std::path::PathBuf>,
    pub dirt: Option<std::path::PathBuf>,
    pub blocks: Option<std::path::PathBuf>,
    /// Footways of asphalt, of concrete slabs and of cobbles, each with the stock kerb.
    pub walk_asphalt: Option<std::path::PathBuf>,
    pub walk_concrete: Option<std::path::PathBuf>,
    pub walk_sett: Option<std::path::PathBuf>,
}

/// A texture of the installation by its file name (`Texture`, then the splines' texture
/// folders).
fn installed(omsi: &std::path::Path, names: &[&str]) -> Option<std::path::PathBuf> {
    let sub = |dir: &std::path::Path, want: &str| std::fs::read_dir(dir).ok().into_iter().flatten().flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|f| f.to_string_lossy().eq_ignore_ascii_case(want)));
    let mut dirs: Vec<std::path::PathBuf> = sub(omsi, "texture").into_iter().collect();
    if let Some(sp) = sub(omsi, "splines") {
        let mut v: Vec<std::path::PathBuf> = std::fs::read_dir(&sp).ok().into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).filter_map(|p| sub(&p, "texture")).collect();
        v.sort();
        dirs.extend(v);
    }
    for n in names {
        for d in &dirs {
            if let Some(p) = sub(d, n).filter(|p| p.is_file()) {
                return Some(p);
            }
        }
    }
    None
}

/// A footway picture: the stock footway's kerb (its last tenth) with `pave` (repeated twice)
/// in place of its paving, made a little lighter or darker by `shade`; written once into
/// `dir` as `name`.
fn footway_picture(kerb: &std::path::Path, pave: &std::path::Path, shade: f32, dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let out = dir.join(name);
    if out.is_file() {
        return Some(out);
    }
    let k = omsi_texture::decode_file(kerb).ok()?;
    let p = omsi_texture::decode_file(pave).ok()?;
    let (w, h) = (k.width.max(256), k.height.max(256));
    let kimg = image::imageops::resize(&image::RgbaImage::from_raw(k.width as u32, k.height as u32, k.rgba.clone())?, w as u32, h as u32, image::imageops::FilterType::Triangle);
    let pimg = image::RgbaImage::from_raw(p.width as u32, p.height as u32, p.rgba.clone())?;
    let mut img = kimg.clone();
    let cut = (w as f32 * 0.9) as u32;
    for y in 0..h as u32 {
        for x in 0..cut {
            let (u, v) = ((x as f32 / cut as f32 * 2.0).fract(), y as f32 / h as f32);
            let q = pimg.get_pixel(((u * p.width as f32) as u32).min(p.width as u32 - 1), ((v * p.height as f32) as u32).min(p.height as u32 - 1)).0;
            img.put_pixel(x, y, image::Rgba([(q[0] as f32 * shade).min(255.0) as u8, (q[1] as f32 * shade).min(255.0) as u8, (q[2] as f32 * shade).min(255.0) as u8, 255]));
        }
    }
    std::fs::create_dir_all(dir).ok()?;
    image::DynamicImage::ImageRgba8(img).to_rgb8().save(&out).ok()?;
    Some(out)
}

/// The paving part of a footway picture (its first nine tenths, without the kerb), written
/// once into `dir` as `name`: a roadway of the same paving.
fn paving_only(src: &std::path::Path, dir: &std::path::Path, name: &str) -> Option<std::path::PathBuf> {
    let out = dir.join(name);
    if out.is_file() {
        return Some(out);
    }
    let t = omsi_texture::decode_file(src).ok()?;
    let img = image::RgbaImage::from_raw(t.width as u32, t.height as u32, t.rgba.clone())?;
    let cut = ((t.width as f32 * 0.88) as u32).max(1);
    let part = image::imageops::crop_imm(&img, 0, 0, cut, t.height as u32).to_image();
    let part = image::imageops::resize(&part, t.width as u32, t.height as u32, image::imageops::FilterType::Triangle);
    std::fs::create_dir_all(dir).ok()?;
    image::DynamicImage::ImageRgba8(part).to_rgb8().save(&out).ok()?;
    Some(out)
}

impl Looks {
    pub fn new(base: &DesignLooks, omsi: &std::path::Path, content: &std::path::Path) -> Looks {
        let tex_dir = content.join("Splines").join("openMapper").join("texture");
        let slabs = base.concrete.clone().or_else(|| installed(omsi, &["str_betonplatten.bmp"]));
        let gravel = base.gravel.clone().or_else(|| installed(omsi, &["va_kies.bmp", "kies.bmp", "schotter.bmp"]));
        let dirt = installed(omsi, &["erde1.bmp", "dreck.bmp", "Tel_Sandweg.bmp"]).or_else(|| gravel.clone());
        let blocks = installed(omsi, &["str_verbund1.bmp"]).and_then(|b| paving_only(&b, &tex_dir, "rn_blocks.bmp"));
        let kerb = &base.paving;
        let walk_asphalt = footway_picture(kerb, &base.asphalt, 1.3, &tex_dir, "rn_walk_asphalt2.bmp");
        let walk_concrete = slabs.as_ref().and_then(|c| footway_picture(kerb, c, 1.0, &tex_dir, "rn_walk_concrete.bmp"));
        let walk_sett = base.sett.as_ref().and_then(|c| footway_picture(kerb, c, 1.05, &tex_dir, "rn_walk_sett.bmp"));
        Looks { base: base.clone(), slabs, gravel, dirt, blocks, walk_asphalt, walk_concrete, walk_sett }
    }

    /// The picture of a roadway's surface, and how many metres one picture of it covers when
    /// laid at its real size.
    fn roadway(&self, s: Surface) -> (std::path::PathBuf, f32) {
        let b = &self.base;
        let or = |p: &Option<std::path::PathBuf>, t: f32| p.clone().map(|p| (p, t));
        match s {
            Surface::Asphalt | Surface::AsphaltWorn => Some((b.asphalt.clone(), 4.0)),
            Surface::Sett => or(&b.sett, 3.0),
            Surface::PavingStones => or(&self.blocks, 2.5).or_else(|| or(&b.sett, 3.0)),
            Surface::Concrete | Surface::ConcreteSlabs => or(&self.slabs, if s == Surface::Concrete { 7.0 } else { 6.0 }),
            Surface::Gravel => or(&self.gravel, 3.0),
            Surface::Dirt => or(&self.dirt, 4.0),
            Surface::Grass => or(&b.grass, 4.0),
        }
        .unwrap_or_else(|| (b.asphalt.clone(), 4.0))
    }

    /// The picture of a footway (with its kerb) of a surface.
    fn footway(&self, s: Surface) -> std::path::PathBuf {
        match s {
            Surface::Asphalt | Surface::AsphaltWorn => self.walk_asphalt.clone(),
            Surface::Concrete | Surface::ConcreteSlabs => self.walk_concrete.clone(),
            Surface::Sett => self.walk_sett.clone(),
            _ => None,
        }
        .unwrap_or_else(|| self.base.paving.clone())
    }

    /// The picture of a verge (or a median's strip).
    fn verge(&self, s: Surface) -> std::path::PathBuf {
        let b = &self.base;
        match s {
            Surface::Sett => b.sett.clone(),
            Surface::Gravel | Surface::Dirt => self.gravel.clone(),
            Surface::PavingStones => Some(b.paving.clone()),
            _ => None,
        }
        .or_else(|| b.grass.clone())
        .unwrap_or_else(|| b.paving.clone())
    }
}

/// The road type of a cross-section (its name sums it up so equal sections share one type).
pub(crate) fn spec_of(sec: &Section, looks: &Looks, left_hand: bool) -> RoadSpec {
    let two_way = sec.lanes_fwd > 0 && sec.lanes_back > 0;
    let (s0, s1) = (&sec.sides[0], &sec.sides[1]);
    let style = rn::section::style_named(&sec.style);
    let median_tex = match sec.median {
        Median::Grass => looks.verge(Surface::Grass),
        Median::Kerbed => looks.base.paving.clone(),
        _ => std::path::PathBuf::new(),
    };
    let (roadway_tex, roadway_tile) = looks.roadway(sec.surface);
    // (fresh dark asphalt on main roads, a little lighter on streets, lighter still and
    // greyer on yards and lanes: a town's roads are not all of one shade)
    let asphalt = matches!(sec.surface, Surface::Asphalt | Surface::AsphaltWorn);
    let class = style.map(|s| s.class);
    use rn::section::StyleClass as C;
    let roadway_shade = match (asphalt, class) {
        (false, _) => 1.0,
        (true, Some(C::Highway | C::Main)) => 0.92,
        (true, Some(C::Service | C::Track)) => 1.1,
        (true, Some(C::Rural)) => 1.04,
        _ => 1.0,
    };
    let walk = |side: &rn::section::Side| looks.footway(side.sidewalk_surface);
    let mut spec = RoadSpec {
        name: String::new(),
        lanes_fwd: sec.lanes_fwd.max(u8::from(sec.lanes_back == 0)),
        lanes_back: sec.lanes_back,
        lane_width: sec.lane_width as f32,
        median: if two_way { sec.median_width as f32 } else { 0.0 },
        median_raised: two_way && matches!(sec.median, Median::Kerbed | Median::Grass),
        footway: s0.sidewalk as f32,
        footway_right: Some(s1.sidewalk as f32),
        kerb: s0.kerb.max(s1.kerb) as f32,
        roadway_tex,
        roadway_tile,
        roadway_shade,
        roadway_worn: sec.surface == Surface::AsphaltWorn,
        // (the kerbs are drawn from the stock footway picture's kerb part, whatever the
        // footway is paved with)
        footway_tex: walk(s0),
        footway_right_tex: walk(s1),
        median_tex,
        marked: true,
        left_hand,
        shoulder: [s0.shoulder as f32, s1.shoulder as f32],
        // (a verge is the strip between kerb and footway: none without a footway past it)
        verge: [if s0.sidewalk > 0.0 { s0.verge as f32 } else { 0.0 }, if s1.sidewalk > 0.0 { s1.verge as f32 } else { 0.0 }],
        verge_tex: looks.verge(if s0.verge > 0.0 { s0.verge_surface } else { s1.verge_surface }),
        ..Default::default()
    };
    spec.markings = markings_of(sec, &spec);
    spec.marked = !spec.markings.is_empty();
    // (one type for each look: a short readable part and a hash of everything)
    let key = format!("{sec:?}{left_hand}{:?}{:?}", looks.base, spec);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    spec.name = format!("rn {} {}x{} {:08x}", sec.style, sec.lanes_fwd, sec.lanes_back, h as u32);
    spec
}

/// The painted lines of a cross-section, across the road type's roadway.
/// Cut the segments into pieces no longer than `max_len`, each a whole number of the painted
/// texture's periods `period` where it can be (a spline starts its texture afresh, so a piece
/// of any other length breaks the dashes into a doubled or a long one at the next joint).
/// Only the last piece of each segment takes the leftover.
fn split_periodic(segs: &[Seg], max_len: f64, period: f64) -> Vec<Seg> {
    if period < 1.0 || period > max_len {
        return roads::split(segs, max_len);
    }
    let step = (max_len / period).floor().max(1.0) * period;
    let mut out = Vec::new();
    for s in segs {
        let mut a = 0.0;
        while s.length - a > step + 2.0 {
            out.push(s.piece(a, a + step));
            a += step;
        }
        // (what is left: a whole number of periods, and what does not fill one at the end)
        let rest = s.length - a;
        let whole = (rest / period).floor() * period;
        if whole >= period && rest - whole >= 2.0 {
            out.push(s.piece(a, a + whole));
            a += whole;
        }
        out.push(s.piece(a, s.length));
    }
    out
}

fn markings_of(sec: &Section, spec: &RoadSpec) -> Vec<Marking> {
    let m = sec.markings;
    let style = |l: Line| match l {
        Line::None => None,
        Line::Dashed => Some(MarkStyle::Dashed),
        Line::Solid => Some(MarkStyle::Solid),
        Line::Double => Some(MarkStyle::Double),
        Line::SolidDashed => Some(MarkStyle::SolidDashed),
    };
    let lw = spec.lane_width;
    let (xl, xr) = spec.edges();
    let (xl, xr) = (xl + spec.shoulder[0], xr - spec.shoulder[1]);
    let mut v = Vec::new();
    let line = |x: f32, s: MarkStyle, colour: [u8; 3]| Marking { x, style: s, color: colour, ..Default::default() };
    if let Some(s) = style(m.edges) {
        v.push(line(xl + 0.25, s, WHITE));
        v.push(line(xr - 0.25, s, WHITE));
    }
    let two_way = spec.lanes_fwd > 0 && spec.lanes_back > 0;
    if two_way {
        let off = spec.centerline();
        let gap = spec.median_width() / 2.0;
        if gap > 0.0 {
            // (the median's own edges are kerbs or hatching: lines beside it only when painted)
            if sec.median == Median::Painted {
                v.push(line(off - gap, MarkStyle::Solid, WHITE));
                v.push(line(off + gap, MarkStyle::Solid, WHITE));
            }
        } else if let Some(s) = style(m.centre) {
            v.push(line(off, s, if m.yellow_centre { YELLOW } else { WHITE }));
        }
        if let Some(s) = style(m.lanes) {
            for i in 1..spec.lanes_back {
                v.push(line(off - gap - i as f32 * lw, s, WHITE));
            }
            for i in 1..spec.lanes_fwd {
                v.push(line(off + gap + i as f32 * lw, s, WHITE));
            }
        }
    } else if let Some(s) = style(m.lanes) {
        for i in 1..(spec.lanes_fwd + spec.lanes_back) {
            v.push(line(xl + i as f32 * lw, s, WHITE));
        }
    }
    v
}

/// The steepest a street climbs off the ground to its lift (rise per metre).
const LIFT_GRADE: f64 = 0.08;

/// The design's lifts made into one road that can be driven: two streets joined end to end at
/// the same height off the ground where they meet, every street on the ground where it meets a
/// junction or stops, and no street climbing steeper than [`LIFT_GRADE`] from either end. A
/// bridge whose approaches are too short to reach its deck stands only as high as they reach
/// (a road that leaps up metres at a joint, or a junction lifted onto its bridge's deck, is
/// worse than a low bridge). In step with `d.streets`; empty where a street lies on the ground.
pub(crate) fn fair_lifts(d: &rn::Design) -> Vec<Vec<(f64, f64)>> {
    let n = d.streets.len();
    let len: Vec<f64> = d.streets.iter().map(|s| s.segs.iter().map(|g| g.length).sum::<f64>()).collect();
    if !d.lifts.iter().any(|l| !l.is_empty()) {
        return vec![Vec::new(); n];
    }
    let by_street: std::collections::HashMap<usize, usize> = d.streets.iter().enumerate().map(|(i, st)| (st.street, i)).collect();
    let raw = |i: usize, s: f64| d.lifts.get(i).map_or(0.0, |l| rn::design::lift_at(l, s));
    // how far off the ground each end of each street may be
    let mut bound = vec![[f64::INFINITY; 2]; n];
    for (i, st) in d.streets.iter().enumerate() {
        for e in 0..2 {
            if matches!(st.ends[e], rn::junction::EndAt::Junction { .. } | rn::junction::EndAt::DeadEnd) {
                bound[i][e] = 0.0;
            }
        }
    }
    // (level for the first metres off a junction: an arm the junction needs longer than
    // designed is cut back there, and must not climb onto the plate)
    let flat: Vec<[f64; 2]> = d.streets.iter().map(|st| st.ends.map(|e| if matches!(e, rn::junction::EndAt::Junction { .. }) { 8.0 } else { 0.0 })).collect();
    let at = |bound: &[[f64; 2]], i: usize, s: f64| {
        let (a, b) = ((s - flat[i][0]).max(0.0), (len[i] - s - flat[i][1]).max(0.0));
        let m = (bound[i][0] + LIFT_GRADE * a).min(bound[i][1] + LIFT_GRADE * b).max(0.0);
        raw(i, s).clamp(-m, m)
    };
    for _ in 0..64 {
        let mut changed = false;
        for (i, st) in d.streets.iter().enumerate() {
            for e in 0..2 {
                let rn::junction::EndAt::Joined { street, at_end } = st.ends[e] else { continue };
                let Some(&j) = by_street.get(&street) else { continue };
                let (a, b) = (at(&bound, i, if e == 1 { len[i] } else { 0.0 }), at(&bound, j, if at_end { len[j] } else { 0.0 }));
                // (both the lower of the two; a bridge meeting a tunnel: the ground)
                let v = if a * b <= 0.0 { 0.0 } else { a.abs().min(b.abs()) };
                let f = at_end as usize;
                if v < bound[i][e] - 1e-6 {
                    bound[i][e] = v;
                    changed = true;
                }
                if v < bound[j][f] - 1e-6 {
                    bound[j][f] = v;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    (0..n)
        .map(|i| {
            let steps = (len[i] / 2.5).ceil().max(1.0) as usize;
            let l: Vec<(f64, f64)> = (0..=steps).map(|k| len[i] * k as f64 / steps as f64).map(|s| (s, at(&bound, i, s))).collect();
            if l.iter().any(|p| p.1.abs() > 0.05) { l } else { Vec::new() }
        })
        .collect()
}

/// The ground's plane under a junction from its arms' ends: (height at the centre, slope east
/// and north), no steeper than 8 %.
fn junction_plane(doc: &Document, j: &rn::junction::Junction) -> (f64, [f64; 2]) {
    let pts: Vec<DVec3> = j.arms.iter().map(|a| a.end_frame(j.centre).at).chain([j.centre]).map(|p| p.extend(doc.ground(p))).collect();
    let n = pts.len() as f64;
    let c = j.centre;
    let (mx, my, mz) = (pts.iter().map(|p| p.x - c.x).sum::<f64>() / n, pts.iter().map(|p| p.y - c.y).sum::<f64>() / n, pts.iter().map(|p| p.z).sum::<f64>() / n);
    let (mut sxx, mut sxy, mut syy, mut sxz, mut syz) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for p in &pts {
        let (x, y, z) = (p.x - c.x - mx, p.y - c.y - my, p.z - mz);
        sxx += x * x;
        sxy += x * y;
        syy += y * y;
        sxz += x * z;
        syz += y * z;
    }
    let det = sxx * syy - sxy * sxy;
    let (mut gx, mut gy) = if det.abs() > 1e-6 { ((sxz * syy - syz * sxy) / det, (syz * sxx - sxz * sxy) / det) } else { (0.0, 0.0) };
    let len = (gx * gx + gy * gy).sqrt();
    if len > 0.08 {
        gx *= 0.08 / len;
        gy *= 0.08 / len;
    }
    (mz - gx * mx - gy * my, [gx, gy])
}

impl Editor {
    /// The design laid on the map (one undo step). `roots` for the junction objects.
    pub fn build_design(&mut self, assets: &mut Assets, roots: &crate::install::Roots, d: &rn::Design, looks: &DesignLooks) -> DesignReport {
        let mut rep = DesignReport::default();
        let Some(doc) = self.doc.as_ref() else { return rep };
        let Some(content) = self.content_dir.clone() else {
            rep.problems.push("no content folder to write the road types into".into());
            return rep;
        };
        let left_hand = doc.global.left_hand_traffic;
        self.history.begin(tr("Map generator: roads", "Генератор карты: дороги"));
        let keys: Vec<TileKey> = doc.tiles.keys().copied().collect();
        for k in keys {
            self.history.touch_tile(doc, k);
        }
        self.history.touch_global(doc);

        // 1. one road type for each distinct cross-section, and its zebra twin
        let rich = Looks::new(looks, &roots.omsi, &content);
        let mut made: std::collections::HashMap<String, (String, f64)> = Default::default();
        let mut typ: Vec<Option<(String, f64, RoadSpec)>> = Vec::with_capacity(d.streets.len());
        for st in &d.streets {
            let spec = spec_of(&st.section, &rich, left_hand);
            let got = match made.get(&spec.name) {
                Some(t) => Some(t.clone()),
                None => match spec.write(&content) {
                    Ok(rel) => match assets.spline_wait(&rel, 10_000) {
                        Some(m) => {
                            let t = (rel, m.half_width as f64);
                            made.insert(spec.name.clone(), t.clone());
                            Some(t)
                        }
                        None => {
                            rep.problems.push(format!("road type {} did not load", spec.name));
                            None
                        }
                    },
                    Err(e) => {
                        rep.problems.push(format!("road type {}: {e}", spec.name));
                        None
                    }
                },
            };
            typ.push(got.map(|(r, h)| (r, h, spec)));
        }
        rep.types = made.len();

        // 2. the junctions' planes: every road meets its junction at the plane's height
        let planes: Vec<(f64, [f64; 2])> = {
            let doc = self.doc.as_ref().unwrap();
            d.layout.junctions.iter().map(|j| junction_plane(doc, j)).collect()
        };
        let plane_at = |ji: usize, p: DVec2| {
            let (z, g) = planes[ji];
            let c = d.layout.junctions[ji].centre;
            z + g[0] * (p.x - c.x) + g[1] * (p.y - c.y)
        };

        // 3. the streets, each from its start frame to its end frame
        let inside = |doc: &Document, p: DVec2| doc.tiles.contains_key(&tile_of(p));
        // (street, at its end) -> the spline end laid there
        let mut ends: std::collections::HashMap<(usize, bool), (TileKey, i64, bool)> = Default::default();
        // (street -> its pieces laid, in order along it)
        let mut laid_of: std::collections::HashMap<usize, Vec<(TileKey, i64)>> = Default::default();
        let zebras_of = |si: usize| -> Vec<DVec2> { d.zebras.iter().filter(|z| z.street == si).map(|z| z.at).collect() };
        let lifts = fair_lifts(d);
        for (i, st) in d.streets.iter().enumerate() {
            let Some((rel, half, spec)) = typ[i].clone() else { continue };
            let Some(doc) = self.doc.as_ref() else { break };
            let total: f64 = st.segs.iter().map(|g| g.length).sum();
            let segs: Vec<Seg> = st.segs.iter().map(|g| Seg { start: g.start, heading: g.heading, length: g.length, radius: g.radius }).collect();
            let end_z = |doc: &Document, at_end: bool, p: DVec2| match st.ends[at_end as usize] {
                rn::junction::EndAt::Junction { junction, .. } => plane_at(junction, p),
                _ => doc.ground(p),
            };
            // (a tunnel runs below the ground on its designed depth: the ground is not opened
            // over it, but its junctions and traffic keep their road)
            let lift: &[(f64, f64)] = lifts.get(i).map(|l| l.as_slice()).unwrap_or(&[]);
            let axis = if lift.is_empty() { Vec::new() } else { rn::geom::chain_points(&st.segs, 1.0) };
            for run in map_runs(&segs, |p| inside(doc, p)) {
                let Some(doc) = self.doc.as_ref() else { break };
                let (q0, q1) = (run[0].start, run.last().unwrap().end());
                let starts_here = (q0 - segs[0].start).length() < 0.05;
                let ends_here = (q1 - segs.last().unwrap().end()).length() < 0.05;
                let z0 = if starts_here { end_z(doc, false, q0) } else { doc.ground(q0) };
                let z1 = if ends_here { end_z(doc, true, q1) } else { doc.ground(q1) };
                let mut pieces = split_periodic(&run, if lift.is_empty() { 50.0 } else { 15.0 }, if spec.marked { spec.mark_period() as f64 } else { 0.0 });
                // mid-block zebras: the pieces over them in the zebra twin of the type
                let mut zebra: Option<(String, Vec<usize>)> = None;
                let points = zebras_of(st.street);
                if !points.is_empty() {
                    let (split, painted) = crossing_pieces(&pieces, &points, st.section.roadway_width() * 0.5 + 1.5);
                    if !painted.is_empty() {
                        let mut zs = spec.clone();
                        zs.name.push_str(" zebra");
                        zs.markings = zebra_lines(&zs);
                        zs.marked = true;
                        let file = match made.get(&zs.name) {
                            Some(t) => Some(t.0.clone()),
                            None => zs.write(&content).ok().inspect(|r| {
                                let _ = assets.spline_wait(r, 10_000);
                                made.insert(zs.name.clone(), (r.clone(), half));
                            }),
                        };
                        if let Some(file) = file {
                            pieces = split;
                            zebra = Some((file, painted));
                        }
                    }
                }
                // (off the ground: the designed heights at every piece's ends, and their grades)
                let given = (!lift.is_empty()).then(|| {
                    let doc = self.doc.as_ref().unwrap();
                    let mut at: Vec<DVec2> = pieces.iter().map(|g| g.start).collect();
                    at.push(pieces.last().unwrap().end());
                    let mut z: Vec<f64> = at.iter().map(|p| doc.ground(*p) + rn::design::lift_at(lift, rn::geom::project(&axis, *p).0)).collect();
                    // (on the ground at a junction: on its plane, where the plate lies)
                    if starts_here && matches!(st.ends[0], rn::junction::EndAt::Junction { .. }) {
                        z[0] = z0;
                    }
                    if ends_here && matches!(st.ends[1], rn::junction::EndAt::Junction { .. }) {
                        let k = z.len() - 1;
                        z[k] = z1;
                    }
                    let mut s = vec![0.0];
                    for g in &pieces {
                        s.push(s.last().unwrap() + g.length);
                    }
                    let n = z.len();
                    (0..n)
                        .map(|k| {
                            let (a, b) = (k.saturating_sub(1), (k + 1).min(n - 1));
                            let g = if b > a { (z[b] - z[a]) / (s[b] - s[a]).max(0.1) * 100.0 } else { 0.0 };
                            (z[k], g.clamp(-8.0, 8.0))
                        })
                        .collect::<Vec<(f64, f64)>>()
                });
                let (z0, z1) = given.as_ref().map(|g| (g[0].0, g[g.len() - 1].0)).unwrap_or((z0, z1));
                let start = Anchor { pos: DVec3::new(q0.x, q0.y, z0), heading: pieces[0].heading, ..Default::default() };
                let Some(laid) = self.lay_road_with(assets, &rel, &pieces, z0, z1, start, None, half, given) else {
                    rep.problems.push(format!("street at ({:.0}, {:.0}) could not be laid", q0.x, q0.y));
                    continue;
                };
                if let (Some((file, painted)), Some(doc)) = (zebra, self.doc.as_mut()) {
                    if laid.len() == pieces.len() {
                        rep.zebras += painted.len().div_ceil(2);
                        for pi in painted {
                            let (k, id) = laid[pi];
                            if let Some(t) = doc.tiles.get_mut(&k) {
                                if let Some(sp) = t.tile.splines.iter_mut().find(|sp| sp.id == id) {
                                    sp.file = file.clone();
                                    t.touch_content();
                                }
                            }
                        }
                    }
                }
                rep.streets += 1;
                rep.pieces += laid.len();
                laid_of.entry(st.street).or_default().extend(laid.iter().copied());
                if starts_here {
                    ends.insert((st.street, false), (laid[0].0, laid[0].1, false));
                }
                if ends_here {
                    let l = laid[laid.len() - 1];
                    ends.insert((st.street, true), (l.0, l.1, true));
                }
            }
            let _ = total;
        }

        // 4. streets meeting end to end: their ends linked
        for st in &d.streets {
            for at_end in [false, true] {
                if let rn::junction::EndAt::Joined { street, at_end: other } = st.ends[at_end as usize] {
                    if (street, other) < (st.street, at_end) {
                        continue;
                    }
                    if let (Some(a), Some(b), Some(doc)) = (ends.get(&(st.street, at_end)).copied(), ends.get(&(street, other)).copied(), self.doc.as_mut()) {
                        crate::cjunction::map::link(doc, (a.0, a.1), a.2, b.1);
                        crate::cjunction::map::link(doc, (b.0, b.1), b.2, a.1);
                        // (one street running on into the next of its type: its markings run on
                        // too, not started afresh at the joint)
                        let (from, to) = match (a.2, b.2) {
                            (true, false) => ((a, st.street), (b, street)),
                            (false, true) => ((b, street), (a, st.street)),
                            _ => continue,
                        };
                        let (Some(f), Some(t)) = (doc.spline(from.0 .0, from.0 .1).cloned(), doc.spline(to.0 .0, to.0 .1).cloned()) else { continue };
                        if !f.file.eq_ignore_ascii_case(&t.file) || f.mirror != t.mirror {
                            continue;
                        }
                        let shift = f.tex_offset + f.length - t.tex_offset;
                        for &(k, id) in laid_of.get(&to.1).map(|v| v.as_slice()).unwrap_or(&[]) {
                            if let Some(sp) = doc.tiles.get_mut(&k).and_then(|tl| tl.tile.splines.iter_mut().find(|sp| sp.id == id)) {
                                sp.tex_offset += shift;
                                sp.map_chain_offset = sp.map_chain_offset.map(|o| o + shift);
                                if let Some(tl) = doc.tiles.get_mut(&k) {
                                    tl.touch_content();
                                }
                            }
                        }
                    }
                }
            }
        }

        // 5. the junctions and roundabouts, on the design's arms: the roads end on the arms'
        // ends already, so each object is only written over them
        let ring_looks = crate::cjunction::template::looks(&roots.omsi);
        let mut pavement: Vec<[DVec2; 3]> = Vec::new();
        let (asphalt, follow) = (self.asphalt.clone(), self.follow_ground);
        for j in &d.layout.junctions {
            let Some(doc) = self.doc.as_ref() else { break };
            if !inside(doc, j.centre) {
                continue;
            }
            let at: Vec<Option<(TileKey, i64, bool)>> = j.arms.iter().map(|a| ends.get(&(a.street, a.at_end)).copied()).collect();
            // (an arm whose road is off the map or not laid is left out: the junction is still
            // built on the others, so one missing street does not leave a hole round it)
            let arms: Vec<&rn::junction::Arm> = j.arms.iter().zip(&at).filter(|(_, e)| e.is_some()).map(|(a, _)| a).collect();
            let missing = j.arms.len() - arms.len();
            if missing > 0 {
                rep.problems.push(format!("junction at ({:.0}, {:.0}): {missing} of its roads not laid", j.centre.x, j.centre.y));
                if arms.len() < 2 {
                    continue;
                }
            }
            let at: Vec<(TileKey, i64, bool)> = at.into_iter().flatten().collect();
            let Some((mut draft, _)) = crate::cjunction::map::Draft::from_ends(doc, assets, j.centre, &at) else {
                rep.problems.push(format!("junction at ({:.0}, {:.0}): a road end is no road", j.centre.x, j.centre.y));
                continue;
            };
            // (the plate on the ground's plane the roads were laid to meet, not on whatever the
            // ends' heights average to)
            if j.ring.is_none() {
                if let (Some(ji), Some(a0)) = (d.layout.junctions.iter().position(|x| std::ptr::eq(x, j)), draft.junction.arms.first()) {
                    let (z, g) = planes[ji];
                    draft.z = z + a0.profile.road_z;
                    draft.junction.slope = g;
                }
            }
            let left_hand = draft.junction.left_hand;
            for (c, a) in draft.junction.arms.iter_mut().zip(arms.iter().copied()) {
                c.heading = a.heading;
                c.shift = a.shift;
                c.length = Some(a.reach);
                c.corner = a.corner;
                c.crosswalk = a.crosswalk;
                c.stop_line = a.stop_line;
                c.slip = a.slip;
                use crate::cjunction::template::ArmKit as K;
                let kit = match a.kit {
                    rn::junction::ArmKit::Pocket => Some(K::Pocket),
                    rn::junction::ArmKit::Refuge => Some(K::Refuge),
                    rn::junction::ArmKit::Plain => Some(K::Plain),
                    rn::junction::ArmKit::Splitter => None,
                };
                if let Some(k) = kit {
                    crate::cjunction::template::arm_kit(c, k, a.kit_short, left_hand);
                }
            }
            draft.junction.control = match j.control {
                rn::junction::Control::Lights => crate::cjunction::Control::Lights,
                rn::junction::Control::Priority => crate::cjunction::Control::Priority,
                _ => crate::cjunction::Control::Open,
            };
            if let Some(r) = &j.ring {
                let mut ring = crate::cjunction::Ring { radius: r.radius, width: r.width, lanes: r.lanes.max(1) as u32, flare: r.flare, splitter: r.splitter, ..Default::default() };
                // (the design's ring exactly: its pictures only from the installation)
                let (grass, cobbles) = ring_looks.clone();
                ring.flat = r.flat || j.kind == rn::junction::JunctionKind::MiniRoundabout;
                ring.apron = r.apron;
                ring.apron_surface = cobbles.clone();
                ring.island = if ring.flat || !r.grass_island { cobbles.or(grass) } else { grass.or(cobbles) };
                for (c, a) in draft.junction.arms.iter_mut().zip(arms.iter().copied()) {
                    if a.kit == rn::junction::ArmKit::Splitter {
                        crate::cjunction::template::ring_arm(c, &ring);
                    } else {
                        (c.lanes, c.hold, c.taper) = (Vec::new(), None, None);
                        c.stop_line = true;
                    }
                    c.crosswalk = a.crosswalk;
                    c.corner = a.corner.max(1.0);
                }
                draft.junction.ring = Some(ring);
                draft.junction.slope = [0.0, 0.0];
                draft.junction.control = crate::cjunction::Control::Open;
            }
            let slots = draft.sort();
            let ids: Vec<u32> = draft.junction.arms.iter().map(|a| a.id).collect();
            if draft.junction.control == crate::cjunction::Control::Priority {
                draft.junction.major = arms.iter().enumerate().filter(|(_, a)| a.major).map(|(old, _)| ids[slots[old]]).collect();
            }
            // (the design's corners first; a little tighter only when the object's own shape
            // does not close with them)
            let mut placed = false;
            let mut last = String::new();
            for f in [1.0, 0.8, 0.6, 0.4] {
                let mut t = draft.clone();
                if f < 1.0 {
                    for a in &mut t.junction.arms {
                        a.corner *= f;
                    }
                }
                let plan = t.junction.plan();
                if let Some(p) = plan.problems.first() {
                    last = p.clone();
                    continue;
                }
                if crate::cjunction::geom::triangulate(&plan.roadway).is_none() {
                    last = "its shape does not close".into();
                    continue;
                }
                let Some(doc) = self.doc.as_mut() else { break };
                // (an arm that needs more room than the design gave: its road cut back that far)
                let mut cut_ok = true;
                for (i, l) in t.links.iter_mut().enumerate() {
                    let (Some(ap), Some(crate::cjunction::map::Link::End { key, id, at_end })) = (plan.arms.get(i), *l) else { continue };
                    let want = t.junction.arms[i].length.unwrap_or(ap.reach);
                    let more = ap.need.max(ap.reach) - want;
                    if more > 0.05 {
                        rep.problems.push(format!("junction at ({:.0}, {:.0}): an arm {more:.1} m longer than designed", j.centre.x, j.centre.y));
                        match doc.trim(key, id, at_end, more) {
                            Some((key, id, at_end)) => *l = Some(crate::cjunction::map::Link::End { key, id, at_end }),
                            None => cut_ok = false,
                        }
                    }
                }
                if !cut_ok {
                    last = "a road could not be cut back".into();
                    break;
                }
                match crate::cjunction::map::put(doc, roots, &mut t, &plan, asphalt.as_deref(), follow) {
                    Ok(_) => {
                        pavement.extend(t.junction.triangles(&plan).into_iter().map(|tri| tri.p.map(|v| t.centre + v.truncate())));
                        rep.junctions += 1;
                        if j.ring.is_some() {
                            rep.rings += 1;
                        }
                        placed = true;
                    }
                    Err(e) => last = e,
                }
                break;
            }
            if !placed {
                rep.problems.push(format!("junction at ({:.0}, {:.0}): {last}", j.centre.x, j.centre.y));
            }
        }
        rep.cover = PlateCover::new(&pavement, 0.25);

        // 6. the dead ends: each street that stops rounded off, its kerbs and footways run
        // round its end (not cut off square in the grass)
        if let Some(doc) = self.doc.as_mut() {
            let map = crate::editable::safe_name(&doc.dir.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_else(|| "map".into()));
            for (i, st) in d.streets.iter().enumerate() {
                let Some((_, _, spec)) = typ[i].as_ref() else { continue };
                for at_end in [false, true] {
                    if st.ends[at_end as usize] != rn::junction::EndAt::DeadEnd {
                        continue;
                    }
                    let Some(&(k, id, _)) = ends.get(&(st.street, at_end)) else { continue };
                    let Some(sp) = doc.spline(k, id).cloned() else { continue };
                    let curve = omsi_geometry::SplineCurve::from_map(&sp, tile_origin(k));
                    let (p, mut h) = if at_end { (curve.point_at(sp.length), curve.heading_at(sp.length)) } else { (curve.point_at(0.0), curve.heading_at(0.0) + 180.0) };
                    h = roads::norm_deg(h);
                    let x_sign = if at_end != sp.mirror { 1.0 } else { -1.0 };
                    let Some(rel) = dead_end_cap(roots, &map, spec, x_sign, p.z) else { continue };
                    let key = tile_of(p.truncate());
                    let oid = doc.new_id();
                    let org = tile_origin(key);
                    if let Some(t) = doc.tiles.get_mut(&key) {
                        t.tile.objects.push(omsi_map::MapObject { file: rel, id: oid, pos: [p.x - org.x, p.y - org.y, p.z], rot: [h, 0.0, 0.0], ..Default::default() });
                        t.touch_content();
                        rep.ends += 1;
                    }
                }
            }
        }

        // 7. the footpaths
        self.lay_design_paths(assets, d, looks, &mut rep);
        self.finish_step();
        rep
    }
}

/// A street's rounded end where it stops (a dead end): the roadway closed in a half circle
/// between its kerbs, the kerbs, verges and footways run round it, a skirt down into the
/// ground at its outside; as an object of its own. `x_sign` turns the road type's across
/// (right of its way) into right of `out`, the way out of the street at its end. `z` is the
/// road's line's height there. Gives the object's path relative to the content folder.
fn dead_end_cap(roots: &crate::install::Roots, map: &str, spec: &RoadSpec, x_sign: f64, z: f64) -> Option<String> {
    use glam::{Vec2, Vec3};
    let (xl, xr) = spec.edges();
    let (xl, xr) = (xl as f64, xr as f64);
    let (c, r) = ((xl + xr) / 2.0, (xr - xl) / 2.0);
    if r < 0.5 {
        return None;
    }
    let road_h = 0.10;
    let side_h = road_h + spec.kerb as f64;
    let (fl, fr) = (spec.footway_left() as f64, spec.footway_right() as f64);
    let vs = {
        let v = [spec.verge[0] as f64, spec.verge[1] as f64];
        let has = !spec.verge_tex.as_os_str().is_empty();
        [if has && fl > 0.0 { v[0] } else { 0.0 }, if has && fr > 0.0 { v[1] } else { 0.0 }]
    };
    let raised = fl > 0.0 || fr > 0.0;
    // (a file name for the same end, the same files)
    let key = format!("{:?}{x_sign}{:.2}{:.2}{:.2}{:?}{:?}{:?}{:?}", spec.name, xl, xr, spec.kerb, (fl, fr), vs, spec.footway_tex, spec.roadway_tex);
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in key.bytes() {
        h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    let name = format!("rn_end_{:012x}", h & 0xffff_ffff_ffff);
    let rel = format!("Sceneryobjects\\openMapper\\{map}\\{name}\\{name}.sco");
    let _ = z;
    if omsi_cfg::resolve_path(&roots.content, &rel).is_file() {
        return Some(rel);
    }
    // the frame: x right of the way out, y along it; across positions of the road type
    let at = |x: f64, y: f64, h: f64| Vec3::new((x * x_sign) as f32, y as f32, h as f32);
    let mut mesh = openmapper_mesh::Mesh::default();
    let mut materials: Vec<openmapper_mesh::Material> = Vec::new();
    let mut files: Vec<std::path::PathBuf> = Vec::new();
    let mut mat = |file: &std::path::Path, shade: f32| -> u32 {
        let n = file.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        if let Some(i) = materials.iter().position(|m| m.texture.as_deref() == Some(n.as_str())) {
            return i as u32;
        }
        files.push(file.to_path_buf());
        materials.push(openmapper_mesh::Material { name: n.clone(), color: [shade, shade, shade, 1.0], texture: Some(n), ..Default::default() });
        materials.len() as u32 - 1
    };
    let asphalt = mat(&spec.roadway_tex, spec.roadway_shade.min(1.0));
    let tile = if spec.roadway_tile > 0.0 { spec.roadway_tile as f64 } else { 6.0 };
    let walk_l = mat(&spec.footway_tex, 1.0);
    let walk_r = mat(spec.right_tex(), 1.0);
    let verge = if spec.verge_tex.as_os_str().is_empty() { walk_l } else { mat(&spec.verge_tex, 1.0) };
    let n = 16usize;
    // (θ from the right kerb, 0, round the end to the left one, π)
    let pt = |k: usize, rad: f64, h: f64| {
        let t = std::f64::consts::PI * k as f64 / n as f64;
        at(c + rad * t.cos(), rad * t.sin(), h)
    };
    let lerp = |k: usize, a: f64, b: f64| {
        let t = k as f64 / n as f64;
        b * (1.0 - t) + a * t
    };
    let mut quad = |m: &mut openmapper_mesh::Mesh, p: [Vec3; 4], uv: [Vec2; 4], material: u32| {
        // (counter-clockwise seen from above, whichever way x runs)
        let v: Vec<u32> = p.iter().map(|q| m.add_vertex(*q)).collect();
        let up = (p[1] - p[0]).cross(p[2] - p[0]).z >= 0.0;
        if up {
            m.add_face(vec![v[0], v[1], v[2]], vec![uv[0], uv[1], uv[2]], material);
            m.add_face(vec![v[0], v[2], v[3]], vec![uv[0], uv[2], uv[3]], material);
        } else {
            m.add_face(vec![v[0], v[2], v[1]], vec![uv[0], uv[2], uv[1]], material);
            m.add_face(vec![v[0], v[3], v[2]], vec![uv[0], uv[3], uv[2]], material);
        }
    };
    // the roadway: a fan from the middle of the end
    let centre = at(c, 0.0, road_h);
    let cv = mesh.add_vertex(centre);
    let auv = |p: Vec3| Vec2::new(p.x / tile as f32, p.y / tile as f32);
    for k in 0..n {
        let (a, b) = (pt(k, r, road_h), pt(k + 1, r, road_h));
        let (va, vb) = (mesh.add_vertex(a), mesh.add_vertex(b));
        let up = (a - centre).cross(b - centre).z >= 0.0;
        let face = if up { vec![cv, va, vb] } else { vec![cv, vb, va] };
        let uvs = face.iter().map(|&i| auv(if i == cv { centre } else if i == va { a } else { b })).collect();
        mesh.add_face(face, uvs, asphalt);
    }
    let arc = |k: usize| std::f64::consts::PI * r * k as f64 / n as f64;
    let v = |s: f64| (s * 0.2) as f32;
    for k in 0..n {
        let walk = if k < n / 2 { walk_r } else { walk_l };
        let (fa, fb) = (lerp(k, fl, fr), lerp(k + 1, fl, fr));
        let (ga, gb) = (lerp(k, vs[0], vs[1]), lerp(k + 1, vs[0], vs[1]));
        let (sa, sb) = (arc(k), arc(k + 1));
        if raised {
            // kerb face, kerb top
            quad(&mut mesh, [pt(k, r, road_h), pt(k + 1, r, road_h), pt(k + 1, r, side_h), pt(k, r, side_h)], [Vec2::new(0.995, v(sa)), Vec2::new(0.995, v(sb)), Vec2::new(0.953, v(sb)), Vec2::new(0.953, v(sa))], walk);
            let kt = 0.2;
            quad(&mut mesh, [pt(k, r, side_h), pt(k + 1, r, side_h), pt(k + 1, r + kt, side_h), pt(k, r + kt, side_h)], [Vec2::new(0.953, v(sa)), Vec2::new(0.953, v(sb)), Vec2::new(0.900, v(sb)), Vec2::new(0.900, v(sa))], walk);
            let mut rin = r + kt;
            let (wa, wb) = ((ga - kt).max(0.0), (gb - kt).max(0.0));
            if wa + wb > 0.0 {
                quad(&mut mesh, [pt(k, rin, side_h), pt(k + 1, rin, side_h), pt(k + 1, rin + wb, side_h), pt(k, rin + wa, side_h)], [Vec2::new(0.0, v(sa)), Vec2::new(0.0, v(sb)), Vec2::new((wb / 2.0) as f32, v(sb)), Vec2::new((wa / 2.0) as f32, v(sa))], verge);
            }
            // (the footway past the verge; θ's own widths at each end of the strip)
            let (ia, ib) = (rin + wa, rin + wb);
            if fa + fb > 0.0 {
                quad(&mut mesh, [pt(k, ia, side_h), pt(k + 1, ib, side_h), pt(k + 1, ib + fb, side_h), pt(k, ia + fa, side_h)], [Vec2::new(0.900, v(sa)), Vec2::new(0.900, v(sb)), Vec2::new(0.187, v(sb)), Vec2::new(0.187, v(sa))], walk);
            }
            rin = 0.0;
            let _ = rin;
            // the skirt down into the ground at the outside
            let (oa, ob) = (ia + fa, ib + fb);
            quad(&mut mesh, [pt(k, oa, side_h), pt(k + 1, ob, side_h), pt(k + 1, ob, -0.4), pt(k, oa, -0.4)], [Vec2::new(0.187, v(sa)), Vec2::new(0.187, v(sb)), Vec2::new(0.1, v(sb)), Vec2::new(0.1, v(sa))], walk);
        } else {
            quad(&mut mesh, [pt(k, r, road_h), pt(k + 1, r, road_h), pt(k + 1, r, -0.4), pt(k, r, -0.4)], [auv(pt(k, r, 0.0)), auv(pt(k + 1, r, 0.0)), auv(pt(k + 1, r, 0.0)), auv(pt(k, r, 0.0))], asphalt);
        }
    }
    let model = openmapper_mesh::Model { parts: vec![openmapper_mesh::Part::new("end", mesh)], materials };
    let (dir, _) = crate::editable::folder_of(roots, &rel);
    std::fs::create_dir_all(dir.join("texture")).ok()?;
    for f in &files {
        let name = f.file_name()?;
        let to = dir.join("texture").join(name);
        if !to.is_file() {
            std::fs::copy(f, &to).ok()?;
            for ext in ["cfg", "surf"] {
                let side = std::path::PathBuf::from(format!("{}.{ext}", f.display()));
                if side.is_file() {
                    let _ = std::fs::copy(&side, dir.join("texture").join(format!("{}.{ext}", name.to_string_lossy())));
                }
            }
        }
    }
    let src = crate::editable::Source { name: "Street end".into(), model, abs_height: true, ..Default::default() };
    crate::editable::save(roots, &rel, &src).ok()?;
    Some(rel)
}
