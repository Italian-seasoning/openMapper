//! Road types written from a few numbers, and how junctions treat each road type.
//!
//! A street of the street model (`street_model::road_spec`) and a road type asked for over
//! MCP (`road_type`) are written as an ordinary OMSI 2 spline (`.sli`) into
//! `Splines\openMapper\<name>.sli` of the content folder, laid out as the stock roads are:
//! a roadway of lanes (one texture across it), a kerb and a footway each side, height
//! profiles for the ground and the wheels, and a `[path]` for every lane and footway. The
//! textures it names are copied beside it (with their `.cfg` / `.surf` sidecars), so it
//! works on any machine the map goes to.
//!
//! Junction styles (`openMapper\road_styles.json` of the content folder) say, per road
//! type, how large its junctions' corners are and whether they get lights and zebra
//! crossings by themselves; the same file keeps each road type's traffic rules (see
//! [`crate::road_rules`]) and the rows of objects its roads are built with (see
//! [`crate::road_type_rows`]).

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// How a painted line along the road looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkStyle {
    Solid,
    Dashed,
    /// Two solid lines side by side (no overtaking).
    Double,
    /// A solid line with a dashed one beside it (overtaking from the dashed side).
    SolidDashed,
}

/// One painted line along the roadway: where, how it looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Marking {
    /// Across the roadway from its middle (m, right of the road's way positive).
    pub x: f32,
    pub style: MarkStyle,
    pub color: [u8; 3],
    /// The line's width (m); a double line's lines are this wide each.
    pub width: f32,
    /// A dashed line's dash and the gap after it (m).
    pub dash: f32,
    pub gap: f32,
}

pub const WHITE: [u8; 3] = [235, 235, 230];
pub const YELLOW: [u8; 3] = [232, 190, 60];

impl Default for Marking {
    fn default() -> Self {
        Marking { x: 0.0, style: MarkStyle::Solid, color: WHITE, width: 0.12, dash: 3.0, gap: 6.0 }
    }
}

impl Marking {
    /// The lines it is made of: across position, and whether dashed.
    pub fn lines_at(&self) -> Vec<(f32, bool)> {
        let off = (0.1 + self.width) / 2.0;
        match self.style {
            MarkStyle::Solid => vec![(self.x, false)],
            MarkStyle::Dashed => vec![(self.x, true)],
            MarkStyle::Double => vec![(self.x - off, false), (self.x + off, false)],
            MarkStyle::SolidDashed => vec![(self.x - off, false), (self.x + off, true)],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RoadSpec {
    pub name: String,
    /// Lanes the way the road is drawn, and against it (0: one-way).
    pub lanes_fwd: u8,
    pub lanes_back: u8,
    pub lane_width: f32,
    /// A strip between the two ways (m, 0: none).
    pub median: f32,
    /// The strip stands as high as the footways, with a kerb along it (else it lies level with
    /// the roadway).
    pub median_raised: bool,
    /// Footway each side (m, 0: none) and the kerb's height. The footway on the right is the
    /// same unless `footway_right` says otherwise.
    pub footway: f32,
    pub footway_right: Option<f32>,
    /// Traffic keeps left: the lanes' directions are the other way round, the way a left-hand
    /// map has them.
    pub left_hand: bool,
    pub kerb: f32,
    /// A bus pocket: a lane (m, 0: none) beside the roadway on the right, between it and the
    /// footway, for buses to stop in. A road type made with one is what the Roads tool's bus
    /// pocket tool lays where a bay is wanted.
    pub pocket: f32,
    /// Texture files (found in the installation or the content folder).
    pub roadway_tex: PathBuf,
    pub footway_tex: PathBuf,
    /// The right footway's own texture (grass, gravel); the left one's runs on if none. Used
    /// where the footways differ (`footway_right` set).
    pub footway_right_tex: PathBuf,
    /// The middle strip's own texture (grass, paving); the roadway's runs on under it if none.
    pub median_tex: PathBuf,
    /// The lines are painted by the maker (`markings`) onto the roadway texture, which should
    /// be plain asphalt, instead of being the ones the texture has.
    pub marked: bool,
    pub markings: Vec<Marking>,
    /// A strip of roadway outside the outer lanes, left and right (a parking strip, a paved
    /// shoulder, a gutter) (m). The spline's line stays the middle of the lanes (and median):
    /// shoulders of different widths make the roadway lie off it.
    pub shoulder: [f32; 2],
    /// A strip between the kerb and the footway, left and right (grass, gravel) (m), at the
    /// footway's height, in `verge_tex`.
    pub verge: [f32; 2],
    pub verge_tex: PathBuf,
    /// The roadway's picture laid at its real size: one picture of the texture covers this
    /// many metres each way, repeated across and along the roadway (0: the picture stretched
    /// once across the whole roadway, as the stock lane textures are). A road type with it
    /// gets a roadway texture of its own, as one with markings does.
    pub roadway_tile: f32,
    /// The roadway's picture made lighter (above 1) or darker (below 1).
    pub roadway_shade: f32,
    /// Old asphalt: the roadway's picture greyed, with darker patched strips and repairs.
    pub roadway_worn: bool,
}

impl Default for RoadSpec {
    fn default() -> Self {
        RoadSpec { name: String::new(), lanes_fwd: 1, lanes_back: 1, lane_width: 3.5, median: 0.0, median_raised: false, footway: 3.0, footway_right: None, kerb: 0.15, pocket: 0.0, roadway_tex: PathBuf::new(), footway_tex: PathBuf::new(), footway_right_tex: PathBuf::new(), median_tex: PathBuf::new(), marked: false, markings: Vec::new(), left_hand: false, shoulder: [0.0; 2], verge: [0.0; 2], verge_tex: PathBuf::new(), roadway_tile: 0.0, roadway_shade: 1.0, roadway_worn: false }
    }
}

fn num(v: f32) -> String {
    format!("{v:.3}")
}

impl RoadSpec {
    pub fn roadway_width(&self) -> f32 {
        (self.lanes_fwd + self.lanes_back) as f32 * self.lane_width + self.median_width() + self.shoulder[0] + self.shoulder[1]
    }

    /// The roadway's left and right edges (the kerbs), across from the spline's line: the
    /// lanes and median centred on it, the shoulders outside them.
    pub fn edges(&self) -> (f32, f32) {
        let core = (self.lanes_fwd + self.lanes_back) as f32 * self.lane_width + self.median_width();
        (-core / 2.0 - self.shoulder[0], core / 2.0 + self.shoulder[1])
    }

    /// The verges' widths that are drawn (none without a texture or a footway past them).
    fn verges(&self) -> [f32; 2] {
        if self.verge_tex.as_os_str().is_empty() {
            return [0.0; 2];
        }
        [self.verge[0].max(0.0), self.verge[1].max(0.0)]
    }

    /// The middle strip's width (none on a one-way road).
    pub fn median_width(&self) -> f32 {
        if self.lanes_fwd > 0 && self.lanes_back > 0 { self.median } else { 0.0 }
    }

    pub fn footway_left(&self) -> f32 {
        self.footway
    }

    pub fn footway_right(&self) -> f32 {
        self.footway_right.unwrap_or(self.footway)
    }

    /// The texture of the right footway: its own when the footways differ and it has one.
    pub fn right_tex(&self) -> &Path {
        if self.footway_right.is_some() && !self.footway_right_tex.as_os_str().is_empty() { &self.footway_right_tex } else { &self.footway_tex }
    }

    pub fn total_width(&self) -> f32 {
        let v = self.verges();
        self.roadway_width() + self.pocket + self.footway_left() + self.footway_right() + v[0] + v[1]
    }

    /// Where the two ways meet across the roadway (m from its middle): off the middle when one
    /// way has more lanes than the other.
    pub fn centerline(&self) -> f32 {
        (self.lanes_back as f32 - self.lanes_fwd as f32) * self.lane_width / 2.0
    }

    /// The middle strip's left and right edges (m from the roadway's middle), about the centreline.
    pub fn median_edges(&self) -> (f32, f32) {
        let (c, mid) = (self.centerline(), self.median_width());
        (c - mid / 2.0, c + mid / 2.0)
    }

    /// Where a place across the roadway (m from its middle) lies in the roadway texture (0..1).
    pub fn roadway_u(&self, x: f32) -> f32 {
        let rw = self.roadway_width();
        let (xl, mid) = (self.edges().0, self.median_width());
        if mid > 0.0 && !self.median_tex.as_os_str().is_empty() {
            let lanes_w = (rw - mid).max(0.1);
            let (ml, mr) = self.median_edges();
            let u_mid = (ml - xl) / lanes_w;
            if x <= ml {
                (x - xl) / lanes_w
            } else if x >= mr {
                u_mid + (x - mr) / lanes_w
            } else {
                u_mid
            }
        } else {
            (x - xl) / rw.max(0.1)
        }
    }

    /// How far along the road the painted roadway texture runs before it repeats (m): about
    /// ten, a whole number of the first dashed line's periods so its dashes go on unbroken.
    pub fn mark_period(&self) -> f32 {
        let first = self.markings.iter().filter(|m| matches!(m.style, MarkStyle::Dashed | MarkStyle::SolidDashed)).map(|m| (m.dash + m.gap).max(0.5)).next().unwrap_or(10.0);
        (first * (10.0 / first).round().max(1.0)).clamp(2.0, 40.0)
    }

    /// A dashed line's period as painted: the texture's length holds a whole number of them.
    pub fn dash_period(&self, m: &Marking) -> f32 {
        let l = self.mark_period();
        l / (l / (m.dash + m.gap).max(0.5)).round().max(1.0)
    }

    /// The v scale of the roadway's profiles: 0.1 (ten metres to the texture), or the painted
    /// texture's own length.
    fn roadway_v(&self) -> f32 {
        if self.painted() { 1.0 / self.mark_period() } else { 0.1 }
    }

    /// The roadway gets a texture of its own: painted lines, or its picture laid at its real
    /// size, shaded or worn.
    pub fn painted(&self) -> bool {
        self.marked || self.roadway_tile > 0.0 || self.roadway_worn || (self.roadway_shade - 1.0).abs() > 0.01
    }

    fn roadway_tex_name(&self) -> String {
        if self.painted() {
            format!("{}_lines.bmp", self.file_stem())
        } else {
            self.roadway_tex.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()
        }
    }

    /// The markings a road like this usually has: edge lines, the middle (double yellow, or
    /// white edge lines of the strip), dashed lines between lanes of one way.
    pub fn standard_markings(&self) -> Vec<Marking> {
        let (rw, mid, lw) = (self.roadway_width(), self.median_width(), self.lane_width);
        let two_way = self.lanes_fwd > 0 && self.lanes_back > 0;
        let line = |x: f32, style: MarkStyle, color: [u8; 3]| Marking { x, style, color, ..Default::default() };
        let mut v = Vec::new();
        let edge = if self.pocket > 0.0 { MarkStyle::Dashed } else { MarkStyle::Solid };
        let offset = self.centerline();
        let (xl, xr) = self.edges();
        let (xl, xr) = (xl + self.shoulder[0], xr - self.shoulder[1]);
        let _ = rw;
        v.push(line(xl + 0.2, MarkStyle::Solid, WHITE));
        v.push(line(xr - 0.2, edge, WHITE));
        if two_way {
            let gap = mid / 2.0;
            if mid <= 0.0 {
                v.push(line(offset, MarkStyle::Double, YELLOW));
            } else {
                v.push(line(offset - gap - 0.2, MarkStyle::Solid, WHITE));
                v.push(line(offset + gap + 0.2, MarkStyle::Solid, WHITE));
            }
            for i in 1..self.lanes_back {
                v.push(line(offset - gap - i as f32 * lw, MarkStyle::Dashed, WHITE));
            }
            for i in 1..self.lanes_fwd {
                v.push(line(offset + gap + i as f32 * lw, MarkStyle::Dashed, WHITE));
            }
        } else {
            for i in 1..(self.lanes_fwd + self.lanes_back) {
                v.push(line(xl + i as f32 * lw, MarkStyle::Dashed, WHITE));
            }
        }
        v
    }

    /// The roadway texture with the markings painted on: the texture's picture stretched
    /// across the roadway as it is laid (u across, v along `mark_period` metres), lines drawn
    /// with soft edges.
    pub fn painted_roadway(&self) -> Option<image::RgbaImage> {
        let img = omsi_texture::decode_file(&self.roadway_tex).ok()?;
        let src = image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.rgba.clone())?;
        let (w, h) = (1024usize, 512usize);
        let len = self.mark_period();
        let mut buf = if self.roadway_tile > 0.0 { self.tiled_roadway(&src, w, h, len) } else { image::imageops::resize(&src, w as u32, h as u32, image::imageops::FilterType::Triangle) };
        if self.roadway_worn {
            self.wear(&mut buf, len);
        }
        if (self.roadway_shade - 1.0).abs() > 0.01 {
            for p in buf.pixels_mut() {
                for c in 0..3 {
                    p.0[c] = (p.0[c] as f32 * self.roadway_shade).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        for m in &self.markings {
            let period = self.dash_period(m);
            for (x, dashed) in m.lines_at() {
                let (a, b) = (self.roadway_u(x - m.width / 2.0) * w as f32, self.roadway_u(x + m.width / 2.0) * w as f32);
                let (lo, hi) = (a.min(b), a.max(b));
                for px in (lo.floor().max(0.0) as usize)..(hi.ceil().max(0.0) as usize).min(w) {
                    let cover = (hi.min(px as f32 + 1.0) - lo.max(px as f32)).clamp(0.0, 1.0);
                    if cover <= 0.0 {
                        continue;
                    }
                    for py in 0..h {
                        if dashed && ((py as f32 + 0.5) / h as f32 * len) % period >= m.dash.min(period) {
                            continue;
                        }
                        let p = buf.get_pixel_mut(px as u32, py as u32);
                        for c in 0..3 {
                            p.0[c] = (p.0[c] as f32 + (m.color[c] as f32 - p.0[c] as f32) * cover * 0.96) as u8;
                        }
                    }
                }
            }
        }
        Some(buf)
    }

    /// The roadway's picture repeated at its real size (`roadway_tile` metres) over the
    /// roadway as its texture is laid (u across the roadway, `len` metres along), a whole
    /// number of times along so the texture runs on without a seam.
    fn tiled_roadway(&self, src: &image::RgbaImage, w: usize, h: usize, len: f32) -> image::RgbaImage {
        let rw = self.roadway_width().max(0.5);
        let t = self.roadway_tile.max(0.5);
        let ty = len / (len / t).round().max(1.0);
        let (sw, sh) = (src.width() as f32, src.height() as f32);
        // (bilinear, wrapping round the source picture)
        let at = |u: f32, v: f32| -> [f32; 3] {
            let (x, y) = (u.rem_euclid(1.0) * sw - 0.5, v.rem_euclid(1.0) * sh - 0.5);
            let (x0, y0) = (x.floor(), y.floor());
            let (fx, fy) = (x - x0, y - y0);
            let px = |i: f32, j: f32| src.get_pixel((i.rem_euclid(sw)) as u32 % src.width(), (j.rem_euclid(sh)) as u32 % src.height()).0;
            let (a, b, c, d) = (px(x0, y0), px(x0 + 1.0, y0), px(x0, y0 + 1.0), px(x0 + 1.0, y0 + 1.0));
            let mut o = [0.0; 3];
            for k in 0..3 {
                let top = a[k] as f32 * (1.0 - fx) + b[k] as f32 * fx;
                let bot = c[k] as f32 * (1.0 - fx) + d[k] as f32 * fx;
                o[k] = top * (1.0 - fy) + bot * fy;
            }
            o
        };
        let mut out = image::RgbaImage::new(w as u32, h as u32);
        for py in 0..h {
            let along = (py as f32 + 0.5) / h as f32 * len;
            for px in 0..w {
                let across = (px as f32 + 0.5) / w as f32 * rw;
                let c = at(across / t, along / ty);
                out.put_pixel(px as u32, py as u32, image::Rgba([c[0] as u8, c[1] as u8, c[2] as u8, 255]));
            }
        }
        out
    }

    /// Old asphalt: greyed and a little lighter, a darker strip of resurfacing along one wheel
    /// track, and patches of repair (within the picture, so it repeats without a seam).
    fn wear(&self, buf: &mut image::RgbaImage, len: f32) {
        let (w, h) = (buf.width() as usize, buf.height() as usize);
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        for b in self.name.bytes() {
            seed = (seed ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 11) as f32 / (1u64 << 53) as f32
        };
        for p in buf.pixels_mut() {
            let g = (p.0[0] as f32 + p.0[1] as f32 + p.0[2] as f32) / 3.0;
            for c in 0..3 {
                p.0[c] = ((p.0[c] as f32 * 0.4 + g * 0.6) * 1.12 + 6.0).clamp(0.0, 255.0) as u8;
            }
        }
        // patches: rectangles of darker, newer asphalt (m across and along)
        let rw = self.roadway_width().max(0.5);
        let n = (rw * len / 25.0).round().clamp(1.0, 6.0) as usize;
        for _ in 0..n {
            let (pw, ph) = (0.8 + rnd() * 2.2, 0.8 + rnd() * (len * 0.4).max(1.0));
            let (x0, y0) = (rnd() * (rw - pw).max(0.0), rnd() * (len - ph).max(0.0));
            let (ax, bx) = ((x0 / rw * w as f32) as usize, (((x0 + pw) / rw) * w as f32).min(w as f32) as usize);
            let (ay, by) = ((y0 / len * h as f32) as usize, (((y0 + ph) / len) * h as f32).min(h as f32 - 1.0) as usize);
            let k = 0.78 + rnd() * 0.1;
            for y in ay..by {
                for x in ax..bx {
                    let p = buf.get_pixel_mut(x as u32, y as u32);
                    // (a seam of tar round the patch)
                    let edge = x == ax || x + 1 == bx || y == ay || y + 1 == by;
                    let f = if edge { k * 0.8 } else { k };
                    for c in 0..3 {
                        p.0[c] = (p.0[c] as f32 * f) as u8;
                    }
                }
            }
        }
    }

    /// The file name it is saved as.
    pub fn file_stem(&self) -> String {
        let s = crate::omsi_name::ascii_stem(&self.name);
        if s.is_empty() { "road".into() } else { s }
    }

    /// The `.sli` text (OMSI's own keywords; `\n`, turned into CR LF when written).
    pub fn sli(&self) -> String {
        let rw = self.roadway_width();
        let (xl, xr) = self.edges();
        let (fl, fr) = (self.footway_left(), self.footway_right());
        // (the verges lie between the kerbs and the footways: a footway starts past its verge)
        let [vl, vr] = self.verges();
        let (vl, vr) = (if fl > 0.0 { vl } else { 0.0 }, if fr > 0.0 { vr } else { 0.0 });
        let pw = self.pocket.max(0.0);
        // (the right footway and its kerb start past the pocket)
        let xr2 = xr + pw;
        let road_h = 0.10f32;
        let side_h = road_h + self.kerb;
        let mid = self.median_width();
        let own_median = mid > 0.0 && !self.median_tex.as_os_str().as_encoded_bytes().is_empty();
        let raised = mid > 0.0 && self.median_raised;
        let rv = self.roadway_v();
        let mut s = format!("File created with openMapper\n\n[friendlyname]\n{}\n\n", self.name.trim());
        // the ground and the wheels: footways high, the roadway low
        let height = |s: &mut String, a: f32, b: f32, h: f32| {
            let _ = write!(s, "[heightprofile]\n{}\n{}\n{}\n{}\n\n", num(a), num(b), num(h), num(h));
        };
        if fl > 0.0 {
            height(&mut s, xl - vl - fl, xl, side_h);
        }
        let (ml, mr) = self.median_edges();
        if raised {
            height(&mut s, xl, ml, road_h);
            height(&mut s, ml, mr, side_h);
            height(&mut s, mr, xr, road_h);
        } else {
            height(&mut s, xl, xr, road_h);
        }
        if pw > 0.0 {
            height(&mut s, xr, xr2, road_h);
        }
        if fr > 0.0 {
            height(&mut s, xr2, xr2 + vr + fr, side_h);
        }
        let name = |p: &Path| p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let _ = write!(s, "[texture]\n{}\n\n", self.roadway_tex_name());
        let side_tex = (fl > 0.0 || fr > 0.0 || raised) && !self.footway_tex.as_os_str().is_empty();
        let mut next = 1u32;
        let mut side_ix = 0;
        if side_tex {
            let _ = write!(s, "[texture]\n{}\n\n", name(&self.footway_tex));
            side_ix = next;
            next += 1;
        }
        // (the right footway's own picture, when it has one)
        let mut right_ix = side_ix;
        if side_tex && fr > 0.0 && self.right_tex() != self.footway_tex.as_path() {
            let _ = write!(s, "[texture]\n{}\n\n", name(self.right_tex()));
            right_ix = next;
            next += 1;
        }
        let mut median_ix = 0;
        if own_median {
            let _ = write!(s, "[texture]\n{}\n\n", name(&self.median_tex));
            median_ix = next;
            next += 1;
        }
        let mut verge_ix = 0;
        if side_tex && vl + vr > 0.0 {
            let _ = write!(s, "[texture]\n{}\n\n", name(&self.verge_tex));
            verge_ix = next;
        }
        let profile = |s: &mut String, tex: u32, a: (f32, f32, f32, f32), b: (f32, f32, f32, f32)| {
            let _ = write!(s, "[profile]\n{tex}\n\n");
            for p in [a, b] {
                let _ = write!(s, "[profilepnt]\n{}\n{}\n{}\n{}\n\n", num(p.0), num(p.1), num(p.2), num(p.3));
            }
        };
        // the roadway: one texture across it, u 0 at its left edge and 1 at its right (as the
        // stock lane textures are painted); a strip of its own texture in the middle takes its
        // own place, the roadway's u running across the lanes either side of it
        if own_median {
            let lanes_w = rw - mid;
            let u_mid = ((ml - xl) / lanes_w).clamp(0.0, 1.0);
            let y = |on: bool| if on { side_h } else { road_h };
            profile(&mut s, 0, (xl, road_h, 0.0, rv), (ml, road_h, u_mid, rv));
            profile(&mut s, 0, (mr, road_h, u_mid, rv), (xr, road_h, 1.0, rv));
            if raised && side_tex {
                profile(&mut s, side_ix, (ml, road_h, 0.995, 0.2), (ml, y(true), 0.953, 0.2));
                profile(&mut s, side_ix, (mr, y(true), 0.953, 0.2), (mr, road_h, 0.995, 0.2));
            }
            profile(&mut s, median_ix, (ml, y(raised), 0.0, mid), (mr, y(raised), 1.0, mid));
        } else {
            profile(&mut s, 0, (xl, road_h, 0.0, rv), (xr, road_h, 1.0, rv));
            if raised && side_tex {
                profile(&mut s, side_ix, (ml, road_h, 0.995, 0.2), (ml, side_h, 0.953, 0.2));
                profile(&mut s, side_ix, (ml, side_h, 0.953, 0.2), (mr, side_h, 0.187, 0.2));
                profile(&mut s, side_ix, (mr, side_h, 0.953, 0.2), (mr, road_h, 0.995, 0.2));
            }
        }
        if side_tex {
            // kerb face and footway top, on the stock footway texture's kerb and pavement parts
            let t = side_ix;
            if fl > 0.0 {
                if vl > 0.0 {
                    // (the kerb's top, the verge, then the footway)
                    profile(&mut s, t, (xl - 0.2, side_h, 0.900, 0.2), (xl, side_h, 0.953, 0.2));
                    profile(&mut s, verge_ix, (xl - vl, side_h, 0.0, 0.2), (xl - 0.2, side_h, (vl - 0.2).max(0.1) / 2.0, 0.2));
                    profile(&mut s, t, (xl - vl - fl, side_h, 0.187, 0.2), (xl - vl, side_h, 0.900, 0.2));
                } else {
                    profile(&mut s, t, (xl - fl, side_h, 0.187, 0.2), (xl, side_h, 0.953, 0.2));
                }
                profile(&mut s, t, (xl, side_h, 0.953, 0.2), (xl, road_h, 0.995, 0.2));
            }
            if fr > 0.0 {
                let t = right_ix;
                profile(&mut s, t, (xr2, road_h, 0.995, 0.2), (xr2, side_h, 0.953, 0.2));
                if vr > 0.0 {
                    profile(&mut s, t, (xr2, side_h, 0.953, 0.2), (xr2 + 0.2, side_h, 0.900, 0.2));
                    profile(&mut s, verge_ix, (xr2 + 0.2, side_h, 0.0, 0.2), (xr2 + vr, side_h, (vr - 0.2).max(0.1) / 2.0, 0.2));
                    profile(&mut s, t, (xr2 + vr, side_h, 0.900, 0.2), (xr2 + vr + fr, side_h, 0.187, 0.2));
                } else {
                    profile(&mut s, t, (xr2, side_h, 0.953, 0.2), (xr2 + fr, side_h, 0.187, 0.2));
                }
            }
        }
        if pw > 0.0 {
            // the pocket: the roadway's own asphalt at the roadway's scale (u 1 is the roadway's
            // width), centred on the middle of its first lane; squeezed into a sliver of the
            // texture it would be a smear of one column across the whole bay
            let lanes = (self.lanes_fwd + self.lanes_back).max(1) as f32;
            let span = pw / rw.max(0.1);
            let u0 = (0.5 / lanes - span / 2.0).clamp(0.0, (1.0 - span).max(0.0));
            profile(&mut s, 0, (xr, road_h, u0, rv), (xr2, road_h, u0 + span, rv));
        }
        // lanes: against the road's way left of its middle, with it right of it (as OMSI 2's
        // roads are laid out where traffic keeps right; a left-hand map mirrors the spline)
        let mid_gap = mid / 2.0;
        let offset = self.centerline();
        let one_way = self.lanes_back == 0 || self.lanes_fwd == 0;
        // (path direction 0 runs with the road's way, 1 against it; traffic keeping left has them swapped)
        let (with, against) = if self.left_hand && !one_way { (1, 0) } else { (0, 1) };
        if fl > 0.0 {
            let _ = write!(s, "[path]\n1\n{}\n{}\n{}\n2\n\n", num(xl - vl - fl / 2.0), num(side_h), num(fl * 0.4));
        }
        for i in 0..self.lanes_back {
            let x = if one_way { xl + self.shoulder[0] + (i as f32 + 0.5) * self.lane_width } else { offset - mid_gap - (self.lanes_back - i) as f32 * self.lane_width + self.lane_width / 2.0 };
            let _ = write!(s, "[path]\n0\n{}\n{}\n{}\n{against}\n\n", num(x), num(road_h), num(self.lane_width * 0.9));
        }
        for i in 0..self.lanes_fwd {
            let x = if one_way { xl + self.shoulder[0] + (i as f32 + 0.5) * self.lane_width } else { offset + mid_gap + (i as f32 + 0.5) * self.lane_width };
            let _ = write!(s, "[path]\n0\n{}\n{}\n{}\n{with}\n\n", num(x), num(road_h), num(self.lane_width * 0.9));
        }
        if pw > 0.0 {
            // (traffic with the road's way: right of its middle)
            let _ = write!(s, "[path]\n0\n{}\n{}\n{}\n{with}\n\n", num(xr + pw / 2.0), num(road_h), num(pw * 0.9));
        }
        if fr > 0.0 {
            let _ = write!(s, "[path]\n1\n{}\n{}\n{}\n2\n\n", num(xr2 + vr + fr / 2.0), num(side_h), num(fr * 0.4));
        }
        s
    }

    /// Write it into the content folder with its textures; returns its relative path
    /// (`Splines\openMapper\<name>.sli`).
    pub fn write(&self, content: &Path) -> anyhow::Result<String> {
        anyhow::ensure!(self.lanes_fwd + self.lanes_back > 0, "a road needs a lane");
        anyhow::ensure!(self.roadway_tex.is_file(), "the roadway texture is missing");
        let dir = content.join("Splines").join("openMapper");
        let tex_dir = dir.join("texture");
        std::fs::create_dir_all(&tex_dir)?;
        for t in [&self.roadway_tex, &self.footway_tex, &self.footway_right_tex, &self.median_tex, &self.verge_tex].into_iter().filter(|t| t.is_file()) {
            let name = t.file_name().unwrap();
            if t.parent() != Some(tex_dir.as_path()) {
                std::fs::copy(t, tex_dir.join(name))?;
                // (its settings and surface sound go with it)
                for ext in ["cfg", "surf"] {
                    let side = PathBuf::from(format!("{}.{ext}", t.display()));
                    if side.is_file() {
                        std::fs::copy(&side, tex_dir.join(format!("{}.{ext}", name.to_string_lossy())))?;
                    }
                }
            }
        }
        let stem = self.file_stem();
        if self.painted() {
            let img = self.painted_roadway().ok_or_else(|| anyhow::anyhow!("the roadway texture could not be read"))?;
            image::DynamicImage::ImageRgba8(img).to_rgb8().save(tex_dir.join(self.roadway_tex_name()))?;
        }
        let path = dir.join(format!("{stem}.sli"));
        crate::doc::safe::write_atomic(&path, &omsi_cfg::encode_text(&self.sli().replace('\n', "\r\n")))?;
        Ok(format!("Splines\\openMapper\\{stem}.sli"))
    }
}

/// How junctions treat a road type.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct JunctionStyle {
    /// Corners rounded larger (above 1) or tighter (below 1) than the roads' widths ask.
    pub corner: f64,
    /// New junctions with this road get traffic lights / zebra crossings on every arm.
    pub lights: bool,
    pub crossings: bool,
    /// Where it meets another road a junction is made at all (else the roads only cross).
    pub junctions: bool,
}

impl Default for JunctionStyle {
    fn default() -> Self {
        JunctionStyle { corner: 1.0, lights: false, crossings: false, junctions: true }
    }
}

/// The styles of the road types, by relative path (lower case), and the junction piece each
/// one is joined with by preference (the object's relative path).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Styles {
    #[serde(default)]
    pub styles: HashMap<String, JunctionStyle>,
    #[serde(default)]
    pub pieces: HashMap<String, String>,
    /// The traffic rules its roads are built with, for the road types that have them.
    #[serde(default)]
    pub rules: HashMap<String, crate::road_rules::TypeRules>,
    /// The rows of objects its roads are built with (trees, lamps, the car parks of its
    /// parking lanes), for the road types that have them.
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub rows: HashMap<String, crate::road_type_rows::TypeRows>,
}

impl Styles {
    fn path(content: &Path) -> PathBuf {
        content.join("openMapper").join("road_styles.json")
    }

    pub fn load(content: &Path) -> Styles {
        let Ok(text) = std::fs::read_to_string(Self::path(content)) else { return Styles::default() };
        if let Ok(s) = serde_json::from_str::<Styles>(&text) {
            // (the first versions kept just the styles, as a plain map: a style of a road type
            // is an object with "corner" in it, which the named fields do not hold)
            if !s.styles.is_empty() || !s.pieces.is_empty() || !s.rules.is_empty() || !s.rows.is_empty() || text.contains("\"styles\"") {
                return s;
            }
        }
        serde_json::from_str::<HashMap<String, JunctionStyle>>(&text).map(|styles| Styles { styles, ..Default::default() }).unwrap_or_default()
    }

    pub fn save(&self, content: &Path) -> std::io::Result<()> {
        let p = Self::path(content);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        crate::doc::safe::write_atomic(&p, serde_json::to_string_pretty(self).unwrap_or_default().as_bytes())
    }

    pub fn get(&self, rel: &str) -> JunctionStyle {
        self.styles.get(&rel.to_lowercase()).copied().unwrap_or_default()
    }

    pub fn set(&mut self, rel: &str, s: JunctionStyle) {
        if s == JunctionStyle::default() {
            self.styles.remove(&rel.to_lowercase());
        } else {
            self.styles.insert(rel.to_lowercase(), s);
        }
    }

    /// The junction piece a road type is joined with by preference.
    pub fn piece(&self, rel: &str) -> Option<&str> {
        self.pieces.get(&rel.to_lowercase()).map(String::as_str)
    }

    pub fn set_piece(&mut self, rel: &str, piece: Option<String>) {
        match piece {
            Some(p) => self.pieces.insert(rel.to_lowercase(), p),
            None => self.pieces.remove(&rel.to_lowercase()),
        };
    }

    /// The traffic rules a road type's roads are built with (None: it has none).
    pub fn rules(&self, rel: &str) -> Option<&crate::road_rules::TypeRules> {
        self.rules.get(&rel.to_lowercase())
    }

    pub fn set_rules(&mut self, rel: &str, r: crate::road_rules::TypeRules) {
        if r.is_empty() {
            self.rules.remove(&rel.to_lowercase());
        } else {
            self.rules.insert(rel.to_lowercase(), r);
        }
    }

    /// The rows of objects a road type's roads are built with (None: it has none, and never
    /// had).
    pub fn rows(&self, rel: &str) -> Option<&crate::road_type_rows::TypeRows> {
        self.rows.get(&rel.to_lowercase())
    }

    pub fn set_rows(&mut self, rel: &str, r: crate::road_type_rows::TypeRows) {
        if r.is_empty() {
            self.rows.remove(&rel.to_lowercase());
        } else {
            self.rows.insert(rel.to_lowercase(), r);
        }
    }

    /// Whether some road type gives the roads built of it something (rules, rows): the
    /// history then keeps what each edit built.
    pub fn wants_built(&self) -> bool {
        !self.rules.is_empty() || self.rows.values().any(|r| !r.rows.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_made_road_reads_back_as_omsi_reads_it() {
        let dir = std::env::temp_dir().join(format!("om-roadmaker-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tex = dir.join("asph.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([80, 80, 80, 255])).save(&tex).unwrap();
        let side = dir.join("side.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([150, 150, 150, 255])).save(&side).unwrap();
        let spec = RoadSpec { name: "Main street 4".into(), lanes_fwd: 2, lanes_back: 2, lane_width: 3.25, median: 1.0, footway: 2.5, kerb: 0.15, roadway_tex: tex, footway_tex: side, ..Default::default() };
        let content = dir.join("content");
        let rel = spec.write(&content).unwrap();
        assert_eq!(rel, "Splines\\openMapper\\Main_street_4.sli");
        let path = content.join("Splines/openMapper/Main_street_4.sli");
        let s = omsi_scenery::Spline::load(&path).unwrap();
        // four car lanes (two each way), two footways
        let cars: Vec<_> = s.paths.iter().filter(|p| p.kind == 0).collect();
        assert_eq!(cars.len(), 4);
        assert_eq!(s.paths.iter().filter(|p| p.kind == 1).count(), 2);
        assert_eq!(cars.iter().filter(|p| p.start[0] > 0.0 && p.direction == 0).count(), 2, "with the road's way: right of its middle");
        // the roadway spans 4 lanes and the median; the kerbs stand at its edges
        let half = spec.roadway_width() / 2.0;
        assert!((half - 7.0).abs() < 1e-6);
        assert!(s.profiles.iter().any(|p| p.points.iter().any(|q| (q.x - half).abs() < 1e-3)));
        assert!(content.join("Splines/openMapper/texture/asph.png").is_file());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_left_hand_road_has_its_lanes_turned_round_and_a_right_footway_its_own_texture() {
        let mk = |left: bool| RoadSpec { lanes_fwd: 2, lanes_back: 2, left_hand: left, footway: 2.0, footway_right: Some(3.0), footway_tex: PathBuf::from("a.png"), footway_right_tex: PathBuf::from("grass.png"), roadway_tex: PathBuf::from("r.png"), ..Default::default() };
        let (right_text, left_text) = (mk(false).sli(), mk(true).sli());
        let dirs = |t: &str| -> Vec<(bool, bool)> {
            // (is it right of the middle, does it run with the road) of every car lane
            let mut out = Vec::new();
            let parts: Vec<&str> = t.split("[path]").skip(1).collect();
            for p in parts {
                let v: Vec<&str> = p.lines().filter(|l| !l.trim().is_empty()).take(5).collect();
                if v[0].trim() == "0" {
                    out.push((v[1].trim().parse::<f32>().unwrap() > 0.0, v[4].trim() == "0"));
                }
            }
            out
        };
        assert!(dirs(&right_text).iter().all(|(r, with)| r == with), "right of the middle runs with the road");
        assert!(dirs(&left_text).iter().all(|(r, with)| r != with), "left of the middle runs with the road");
        // the right footway has a texture of its own, the left one's stays the first
        assert!(right_text.contains("[texture]\ngrass.png") && right_text.contains("[texture]\na.png"));
        let same = RoadSpec { footway_right: None, ..mk(false) };
        assert!(!same.sli().contains("grass.png"));
        // a one-way road keeps its way
        let one = RoadSpec { lanes_back: 0, left_hand: true, ..mk(false) };
        assert!(dirs(&one.sli()).iter().all(|(_, with)| *with));
    }

    #[test]
    fn a_road_with_a_green_strip_and_one_footway_reads_back() {
        let dir = std::env::temp_dir().join(format!("om-roadmaker2-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |n: &str, c: u8| {
            let p = dir.join(n);
            image::RgbaImage::from_pixel(4, 4, image::Rgba([c, c, c, 255])).save(&p).unwrap();
            p
        };
        let mut spec = RoadSpec { name: "Avenue".into(), lanes_fwd: 2, lanes_back: 2, lane_width: 3.25, median: 4.0, median_raised: true, ..Default::default() };
        spec.footway = 0.0;
        spec.footway_right = Some(2.0);
        spec.roadway_tex = mk("a.png", 80);
        spec.footway_tex = mk("f.png", 150);
        spec.median_tex = mk("g.png", 100);
        let content = dir.join("content");
        spec.write(&content).unwrap();
        let s = omsi_scenery::Spline::load(&content.join("Splines/openMapper/Avenue.sli")).unwrap();
        assert_eq!(s.paths.iter().filter(|p| p.kind == 0).count(), 4);
        // one footway only, on the right
        let walks: Vec<_> = s.paths.iter().filter(|p| p.kind == 1).collect();
        assert_eq!(walks.len(), 1);
        assert!(walks[0].start[0] > 0.0);
        assert!(content.join("Splines/openMapper/texture/g.png").is_file());
        // an old spec file (before these fields) still reads
        let old: RoadSpec = serde_json::from_str("{\"name\":\"x\",\"lanes_fwd\":1,\"lanes_back\":1}").unwrap();
        assert_eq!(old.footway_right(), old.footway);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn more_lanes_one_way_than_the_other_fill_the_roadway_beside_the_strip() {
        let dir = std::env::temp_dir().join(format!("om-roadmaker-uneven-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |n: &str, c: u8| {
            let p = dir.join(n);
            image::RgbaImage::from_pixel(4, 4, image::Rgba([c, c, c, 255])).save(&p).unwrap();
            p
        };
        let spec = RoadSpec { name: "Uneven".into(), lanes_fwd: 2, lanes_back: 3, lane_width: 3.0, median: 2.0, median_raised: true, footway: 2.0, roadway_tex: mk("a.png", 80), footway_tex: mk("f.png", 150), median_tex: mk("g.png", 100), ..Default::default() };
        let content = dir.join("content");
        spec.write(&content).unwrap();
        let s = omsi_scenery::Spline::load(&content.join("Splines/openMapper/Uneven.sli")).unwrap();
        let half = spec.roadway_width() / 2.0;
        let (ml, mr) = spec.median_edges();
        // the strip stands between the ways: three lanes left of it, two right, none on it
        assert!((ml - (-half + 3.0 * 3.0)).abs() < 1e-4 && (mr - (half - 2.0 * 3.0)).abs() < 1e-4);
        let cars: Vec<_> = s.paths.iter().filter(|p| p.kind == 0).collect();
        assert_eq!(cars.len(), 5);
        for p in &cars {
            let x = p.start[0];
            assert!(x > -half && x < half && (x < ml || x > mr), "lane at {x} lies on the strip or off the roadway");
        }
        assert_eq!(cars.iter().filter(|p| p.start[0] < ml && p.direction == 1).count(), 3);
        assert_eq!(cars.iter().filter(|p| p.start[0] > mr && p.direction == 0).count(), 2);
        // the strip's kerbs stand at its edges, not about the roadway's middle
        assert!(s.profiles.iter().any(|p| p.points.iter().any(|q| (q.x - ml).abs() < 1e-3)));
        assert!(s.profiles.iter().any(|p| p.points.iter().any(|q| (q.x - mr).abs() < 1e-3)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_road_with_a_bus_pocket_has_a_lane_for_it_before_the_footway() {
        let dir = std::env::temp_dir().join(format!("om-roadmaker3-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mk = |n: &str, c: u8| {
            let p = dir.join(n);
            image::RgbaImage::from_pixel(4, 4, image::Rgba([c, c, c, 255])).save(&p).unwrap();
            p
        };
        let spec = RoadSpec { name: "Bay".into(), pocket: 3.0, footway: 2.0, roadway_tex: mk("a.png", 80), footway_tex: mk("f.png", 150), ..Default::default() };
        assert!((spec.total_width() - (7.0 + 3.0 + 4.0)).abs() < 1e-6);
        let content = dir.join("content");
        spec.write(&content).unwrap();
        let s = omsi_scenery::Spline::load(&content.join("Splines/openMapper/Bay.sli")).unwrap();
        // the two through lanes and the pocket's, with the road's way, right of the roadway's edge (3.5)
        let cars: Vec<_> = s.paths.iter().filter(|p| p.kind == 0).collect();
        assert_eq!(cars.len(), 3);
        assert!(cars.iter().any(|p| (p.start[0] - 5.0).abs() < 1e-3 && p.direction == 0), "the pocket's lane in the middle of 3.5..6.5");
        // the right footway starts past the pocket
        let walk = s.paths.iter().find(|p| p.kind == 1 && p.start[0] > 0.0).unwrap();
        assert!((walk.start[0] - 7.5).abs() < 1e-3, "{}", walk.start[0]);
        let right = s.profiles.iter().flat_map(|p| p.points.iter()).map(|q| q.x).fold(f32::MIN, f32::max);
        assert!((right - 8.5).abs() < 1e-3, "{right}");
        // the spec reads back, and an old file without a pocket has none
        let old: RoadSpec = serde_json::from_str("{\"name\":\"x\"}").unwrap();
        assert_eq!(old.pocket, 0.0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn painted_markings_are_in_the_roadway_texture_and_the_road_reads_back() {
        let dir = std::env::temp_dir().join(format!("om-roadmaker4-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let tex = dir.join("a.png");
        image::RgbaImage::from_pixel(16, 16, image::Rgba([80, 80, 80, 255])).save(&tex).unwrap();
        let mut spec = RoadSpec { name: "Lined".into(), roadway_tex: tex, marked: true, ..Default::default() };
        spec.markings = spec.standard_markings();
        // two-way, no strip: a double yellow in the middle and an edge line each side
        assert!(spec.markings.iter().any(|m| m.style == MarkStyle::Double && m.x == 0.0));
        let img = spec.painted_roadway().unwrap();
        let at = (spec.roadway_u(0.11) * img.width() as f32) as u32;
        let yellow_at_middle = (0..img.height()).any(|y| img.get_pixel(at, y).0[0] > 150);
        // (the gap between the two lines is asphalt)
        assert_eq!(img.get_pixel(img.width() / 2, 3).0[0], 80);
        assert!(yellow_at_middle);
        // (and plain asphalt where no line is)
        assert_eq!(img.get_pixel(img.width() / 4, 3).0[0], 80);
        let content = dir.join("content");
        spec.write(&content).unwrap();
        assert!(content.join("Splines/openMapper/texture/Lined_lines.bmp").is_file());
        let s = omsi_scenery::Spline::load(&content.join("Splines/openMapper/Lined.sli")).unwrap();
        assert!(s.textures[0].file.eq_ignore_ascii_case("Lined_lines.bmp"), "{}", s.textures[0].file);
        // a dashed line's dashes come a whole number to the texture
        let d = Marking { style: MarkStyle::Dashed, dash: 3.0, gap: 6.0, ..Default::default() };
        let spec2 = RoadSpec { markings: vec![d.clone()], ..spec.clone() };
        assert!((spec2.mark_period() / spec2.dash_period(&d) - (spec2.mark_period() / spec2.dash_period(&d)).round()).abs() < 1e-4);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn styles_keep_only_what_differs() {
        let mut st = Styles::default();
        st.set("Splines\\A.sli", JunctionStyle { lights: true, ..Default::default() });
        st.set("Splines\\B.sli", JunctionStyle::default());
        assert!(st.get("splines\\a.sli").lights);
        assert_eq!(st.styles.len(), 1);
        st.set_piece("Splines\\A.sli", Some("Sceneryobjects\\x.sco".into()));
        assert_eq!(st.piece("splines\\a.sli"), Some("Sceneryobjects\\x.sco"));
        // the file kept by the first versions (the plain map of styles) still loads
        let dir = std::env::temp_dir().join(format!("om-styles-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("openMapper")).unwrap();
        std::fs::write(dir.join("openMapper/road_styles.json"), "{\"splines\\\\a.sli\": {\"corner\": 2.0, \"lights\": true, \"crossings\": false, \"junctions\": true}}").unwrap();
        assert!(Styles::load(&dir).get("splines\\a.sli").lights);
        st.save(&dir).unwrap();
        assert_eq!(Styles::load(&dir).piece("splines\\a.sli"), Some("Sceneryobjects\\x.sco"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
