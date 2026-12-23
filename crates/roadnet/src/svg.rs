//! A design drawn as an SVG (top view, north up) for looking at it without the app: roadways,
//! sidewalks, verges, medians, junction outlines and arms, paths, props, issues.
//!
//! Owner: the QA agent. See `docs/roadnet.md`.
//!
//! Legend (also drawn in the picture's corner):
//! * ground light beige; sidewalks by surface (paving grey-beige, asphalt grey, concrete light),
//!   verges and grass medians green, kerbed medians light grey;
//! * roadways dark grey (asphalt; worn darker), sett brown-grey, concrete light grey, gravel /
//!   dirt tan; kerb lines thin light lines;
//! * lane markings white (yellow centre where the section says so): dashed / solid / double;
//! * junction outlines a slightly bluer grey, bordered; each arm's end frame a small cyan arrow
//!   pointing out of the junction with the arm's number; roundabout islands green (grass) or
//!   paved;
//! * footpaths beige (cycleways pinkish, steps hatched), zebras white stripes;
//! * lamps yellow dots with a short line the way they face; trees green circles; other
//!   furniture small squares (bench brown, bin black, bollard grey, hydrant red, post box
//!   orange, bike stand blue);
//! * issues red rings with their kind's name.

use std::fmt::Write;

use crate::check::{Issue, IssueKind};
use crate::design::Design;
use crate::geom::{self, Bbox, Frame, Seg, V2};
use crate::junction::JunctionKind;
use crate::props::PropKind;
use crate::section::{Line, Median, Section, Surface};
use crate::topo::Kind;

const GROUND: &str = "#efece4";
const JUNCTION: &str = "#62666e";
const JUNCTION_EDGE: &str = "#3d4048";
const ARM: &str = "#00a6c8";
const PATH: &str = "#dccb9f";
const ISSUE: &str = "#e0161b";

fn surface_colour(s: Surface) -> &'static str {
    match s {
        Surface::Asphalt => "#55585e",
        Surface::AsphaltWorn => "#45474b",
        Surface::Concrete => "#9a9a96",
        Surface::ConcreteSlabs => "#8f8e88",
        Surface::Sett => "#7a6c60",
        Surface::PavingStones => "#b9b2a4",
        Surface::Gravel => "#bda67e",
        Surface::Grass => "#9cc47c",
        Surface::Dirt => "#a98e6a",
    }
}

/// Sidewalks and verges are drawn lighter than the same surface on a roadway.
fn walk_colour(s: Surface) -> &'static str {
    match s {
        Surface::Asphalt | Surface::AsphaltWorn => "#a4a5a6",
        Surface::Concrete | Surface::ConcreteSlabs => "#cfcdc6",
        Surface::Sett => "#a89888",
        Surface::PavingStones => "#cdc5b4",
        Surface::Gravel => "#d2bf98",
        Surface::Grass => "#a6cf84",
        Surface::Dirt => "#bfa47e",
    }
}

/// World → picture.
struct View {
    min: V2,
    max: V2,
    k: f64,
}

impl View {
    fn x(&self, p: V2) -> f64 {
        (p.x - self.min.x) * self.k
    }
    fn y(&self, p: V2) -> f64 {
        (self.max.y - p.y) * self.k
    }
    fn sees(&self, b: &Bbox) -> bool {
        b.overlaps(&Bbox { min: self.min, max: self.max })
    }
    /// A length in pixels, at least `min_px`.
    fn px(&self, m: f64, min_px: f64) -> f64 {
        (m * self.k).max(min_px)
    }
}

struct Svg {
    v: View,
    s: String,
}

impl Svg {
    fn pts(&mut self, p: &[V2]) {
        for (i, q) in p.iter().enumerate() {
            let _ = write!(self.s, "{}{:.1} {:.1}", if i == 0 { "M" } else { "L" }, self.v.x(*q), self.v.y(*q));
        }
    }

    fn polygon(&mut self, p: &[V2], fill: &str, extra: &str) {
        if p.len() < 3 || !p.iter().all(|q| q.is_finite()) || !self.v.sees(&Bbox::of(p)) {
            return;
        }
        self.s.push_str("<path d=\"");
        self.pts(p);
        let _ = writeln!(self.s, "Z\" fill=\"{fill}\" {extra}/>");
    }

    fn polyline(&mut self, p: &[V2], stroke: &str, width_px: f64, extra: &str) {
        if p.len() < 2 || !p.iter().all(|q| q.is_finite()) || !self.v.sees(&Bbox::of(p).grow(width_px / self.v.k)) {
            return;
        }
        self.s.push_str("<path d=\"");
        self.pts(p);
        let _ = writeln!(self.s, "\" fill=\"none\" stroke=\"{stroke}\" stroke-width=\"{width_px:.2}\" {extra}/>");
    }

    fn circle(&mut self, c: V2, r_px: f64, attrs: &str) {
        if !c.is_finite() || !self.v.sees(&Bbox { min: c, max: c }.grow(r_px / self.v.k)) {
            return;
        }
        let _ = writeln!(self.s, "<circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"{r_px:.1}\" {attrs}/>", self.v.x(c), self.v.y(c));
    }

    fn text(&mut self, at: V2, size_px: f64, fill: &str, text: &str) {
        if !at.is_finite() || !self.v.sees(&Bbox { min: at, max: at }.grow(size_px * 4.0 / self.v.k)) {
            return;
        }
        let _ = writeln!(
            self.s,
            "<text x=\"{:.1}\" y=\"{:.1}\" font-size=\"{size_px:.1}\" fill=\"{fill}\" stroke=\"#fff\" stroke-width=\"{:.1}\" paint-order=\"stroke\" font-family=\"Helvetica,Arial,sans-serif\">{}</text>",
            self.v.x(at),
            self.v.y(at),
            size_px * 0.25,
            escape(text)
        );
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// A chain as points: arcs every ≤ 1 m (and ≤ 4°), straights by their ends.
fn axis(segs: &[Seg]) -> Vec<V2> {
    let mut out: Vec<V2> = Vec::new();
    for g in segs {
        if !(g.start.is_finite() && g.length.is_finite() && g.radius.is_finite() && g.heading.is_finite()) {
            continue;
        }
        let n = if g.radius == 0.0 { 1 } else { (g.length.max(g.sweep().abs() / 4.0)).ceil().clamp(1.0, 2000.0) as usize };
        let skip = usize::from(!out.is_empty());
        for k in skip..=n {
            out.push(g.point(g.length * k as f64 / n as f64));
        }
    }
    out
}

/// The strip between two signed offsets (+ right) of a line.
fn strip(line: &[V2], a: f64, b: f64) -> Vec<V2> {
    let mut l = geom::offset(line, a);
    let r = geom::offset(line, b);
    l.extend(r.into_iter().rev());
    l
}

/// The design within `view` as an SVG document, `px_per_m` pixels a metre.
pub fn draw(d: &Design, view: Bbox, px_per_m: f64) -> String {
    let k = if px_per_m.is_finite() && px_per_m > 0.0 { px_per_m } else { 1.0 };
    let (w, h) = ((view.max.x - view.min.x) * k, (view.max.y - view.min.y) * k);
    let mut g = Svg { v: View { min: view.min, max: view.max, k }, s: String::new() };
    let _ = writeln!(g.s, "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w:.0}\" height=\"{h:.0}\" viewBox=\"0 0 {w:.1} {h:.1}\">");
    let _ = writeln!(g.s, "<rect width=\"100%\" height=\"100%\" fill=\"{GROUND}\"/>");

    let axes: Vec<Vec<V2>> = d.streets.iter().map(|st| axis(&st.segs)).collect();
    let bridge = |si: usize| d.net.streets.get(si).map(|s| s.bridge || s.layer > 0).unwrap_or(false);
    let tunnel = |si: usize| d.net.streets.get(si).map(|s| s.tunnel || s.layer < 0).unwrap_or(false);
    // ground first, then bridges over everything else; tunnels faint
    let mut order: Vec<usize> = (0..d.streets.len()).collect();
    order.sort_by_key(|&i| {
        let si = d.streets[i].street;
        d.net.streets.get(si).map(|s| crate::check::level(s.layer, s.bridge, s.tunnel)).unwrap_or(0)
    });

    // 1. sidewalks and verges
    g.s.push_str("<g id=\"sides\">\n");
    for &i in &order {
        let (st, a) = (&d.streets[i], &axes[i]);
        let op = if tunnel(st.street) { " opacity=\"0.35\"" } else { "" };
        side_strips(&mut g, a, &st.section, op);
    }
    g.s.push_str("</g>\n");

    // 2. junction outlines, roundabouts
    g.s.push_str("<g id=\"junctions\">\n");
    for j in &d.layout.junctions {
        let sw = g.v.px(0.15, 0.6);
        g.polygon(&j.outline, JUNCTION, &format!("stroke=\"{JUNCTION_EDGE}\" stroke-width=\"{sw:.2}\" stroke-linejoin=\"round\""));
        if let Some(r) = &j.ring {
            // the ring's roadway and its island
            g.circle(j.centre, g.v.px(r.radius, 1.0), &format!("fill=\"{JUNCTION}\""));
            let island = (r.radius - r.width).max(0.5);
            let fill = if r.grass_island { surface_colour(Surface::Grass) } else { walk_colour(Surface::PavingStones) };
            g.circle(j.centre, g.v.px(island, 1.0), &format!("fill=\"{fill}\" stroke=\"#ddd\" stroke-width=\"{:.2}\"", g.v.px(0.2, 0.6)));
            // the ring's lane edge, dashed (give-way into it)
            g.circle(j.centre, g.v.px(r.radius - 0.4, 1.0), &format!("fill=\"none\" stroke=\"#fff\" stroke-width=\"{:.2}\" stroke-dasharray=\"{:.1} {:.1}\" opacity=\"0.8\"", g.v.px(0.12, 0.5), g.v.px(1.5, 2.0), g.v.px(1.5, 2.0)));
        } else if j.kind == JunctionKind::MiniRoundabout {
            g.circle(j.centre, g.v.px(2.0, 1.5), &format!("fill=\"#fff\" opacity=\"0.85\""));
        }
    }
    g.s.push_str("</g>\n");

    // 3. roadways, medians, kerbs
    g.s.push_str("<g id=\"roadways\">\n");
    for &i in &order {
        let (st, a) = (&d.streets[i], &axes[i]);
        let sec = &st.section;
        let br = bridge(st.street);
        let op = if tunnel(st.street) { " opacity=\"0.35\"" } else { "" };
        let road = strip(a, -sec.kerb_offset(0), sec.kerb_offset(1));
        if br {
            // a bridge: a dark parapet round it
            let e = strip(a, -sec.half_width(0) - 0.6, sec.half_width(1) + 0.6);
            g.polygon(&e, "#2b2b2b", "opacity=\"0.6\"");
            side_strips(&mut g, a, sec, "");
        }
        g.polygon(&road, surface_colour(sec.surface), op);
        if sec.median_width > 0.0 && sec.median != Median::None {
            let m = strip(a, -sec.median_width * 0.5, sec.median_width * 0.5);
            let (fill, extra) = match sec.median {
                Median::Grass => (surface_colour(Surface::Grass), String::new()),
                Median::Kerbed => (walk_colour(Surface::PavingStones), String::new()),
                _ => (surface_colour(sec.surface), format!("stroke=\"#fff\" stroke-width=\"{:.2}\" stroke-dasharray=\"{:.1} {:.1}\"", g.v.px(0.15, 0.6), g.v.px(0.5, 1.0), g.v.px(0.5, 1.0))),
            };
            g.polygon(&m, fill, &format!("{extra}{op}"));
        }
        for (side, sign) in [(0usize, -1.0), (1, 1.0)] {
            if sec.sides[side].kerb > 0.0 {
                let l = geom::offset(a, sign * sec.kerb_offset(side));
                g.polyline(&l, "#d9d6cf", g.v.px(0.15, 0.6), op);
            }
        }
    }
    g.s.push_str("</g>\n");

    // 4. markings
    g.s.push_str("<g id=\"markings\" stroke-linecap=\"butt\">\n");
    for &i in &order {
        markings(&mut g, &axes[i], &d.streets[i].section);
    }
    g.s.push_str("</g>\n");

    // 5. zebras
    g.s.push_str("<g id=\"zebras\">\n");
    for z in &d.zebras {
        let Some(st) = d.streets.iter().find(|s| s.street == z.street) else { continue };
        let f = geom::chain_at(&st.segs, z.along);
        let (l, r) = (-st.section.kerb_offset(0) + 0.3, st.section.kerb_offset(1) - 0.3);
        let mut x = l;
        while x + 0.5 <= r + 1e-9 {
            let c = |a: f64, b: f64| f.local(a, b);
            g.polygon(&[c(-1.5, x), c(1.5, x), c(1.5, x + 0.5), c(-1.5, x + 0.5)], "#f4f4f4", "");
            x += 1.0;
        }
    }
    g.s.push_str("</g>\n");

    // 6. paths
    g.s.push_str("<g id=\"paths\" stroke-linejoin=\"round\" stroke-linecap=\"round\">\n");
    for p in &d.paths {
        let (fill, edge) = match p.kind {
            Kind::Cycleway => ("#e2b8a8", "#b98c7c"),
            Kind::Pedestrian => ("#ddd2c0", "#b8ab92"),
            Kind::Steps => ("#d4c29a", "#8f7d58"),
            _ => (PATH, "#b9a676"),
        };
        let wpx = g.v.px(p.width, 1.2);
        let op = if p.tunnel || p.layer < 0 { " opacity=\"0.4\"" } else { "" };
        if p.bridge || p.layer > 0 {
            g.polyline(&p.pts, "#2b2b2b", wpx + g.v.px(0.8, 1.0), "opacity=\"0.6\"");
        }
        g.polyline(&p.pts, edge, wpx + g.v.px(0.3, 0.6), op);
        let dash = if p.kind == Kind::Steps { format!(" stroke-dasharray=\"{:.1} {:.1}\"", g.v.px(0.3, 1.0), g.v.px(0.3, 1.0)) } else { String::new() };
        g.polyline(&p.pts, fill, wpx, &format!("{op}{dash}"));
    }
    g.s.push_str("</g>\n");

    // 7. junction arms: end frames as arrows, numbered
    g.s.push_str("<g id=\"arms\">\n");
    for (ji, j) in d.layout.junctions.iter().enumerate() {
        for (ai, a) in j.arms.iter().enumerate() {
            let f = a.end_frame(j.centre);
            if !f.at.is_finite() {
                continue;
            }
            // the end line across the roadway
            let across = [f.local(0.0, -a.section.kerb_offset(0)), f.local(0.0, a.section.kerb_offset(1))];
            g.polyline(&across, ARM, g.v.px(0.25, 1.0), "");
            arrow(&mut g, f, 3.0, ARM);
            let size = g.v.px(1.6, 7.0);
            g.text(f.local(1.0, a.section.kerb_offset(1) + 0.6), size, "#006f86", &format!("{ai}"));
        }
        if g.v.k >= 2.0 {
            let size = g.v.px(1.4, 6.0);
            g.text(j.centre, size, "#203040", &format!("J{ji}"));
        }
    }
    g.s.push_str("</g>\n");

    // 8. props
    g.s.push_str("<g id=\"props\">\n");
    for p in d.props.iter().filter(|p| p.kind == PropKind::Tree) {
        let r = 2.2 * p.scale.clamp(0.3, 3.0);
        let fill = if p.hint == "conifer" { "#2f6b3a" } else { "#4f9a45" };
        g.circle(p.at, g.v.px(r, 2.0), &format!("fill=\"{fill}\" fill-opacity=\"0.75\" stroke=\"#2d5a27\" stroke-width=\"{:.2}\"", g.v.px(0.1, 0.5)));
    }
    for p in d.props.iter().filter(|p| p.kind != PropKind::Tree) {
        match p.kind {
            PropKind::Lamp => {
                let f = Frame::new(p.at, p.heading);
                g.polyline(&[p.at, f.local(1.8, 0.0)], "#8a6d00", g.v.px(0.2, 1.0), "stroke-linecap=\"round\"");
                g.circle(p.at, g.v.px(0.45, 2.2), &format!("fill=\"#ffd21f\" stroke=\"#6b5400\" stroke-width=\"{:.2}\"", g.v.px(0.08, 0.5)));
            }
            _ => {
                let colour = match p.kind {
                    PropKind::Bench => "#7a4a22",
                    PropKind::Bin => "#1b1b1b",
                    PropKind::Bollard => "#8c8c8c",
                    PropKind::Hydrant => "#d42a1f",
                    PropKind::PostBox => "#ef8a10",
                    PropKind::BikeStand => "#2a62c9",
                    _ => "#444",
                };
                let f = Frame::new(p.at, p.heading);
                let s = 0.45;
                let sq = [f.local(-s, -s), f.local(-s, s), f.local(s, s), f.local(s, -s)];
                if g.v.k * 0.9 < 2.5 {
                    g.circle(p.at, 1.4, &format!("fill=\"{colour}\""));
                } else {
                    g.polygon(&sq, colour, "");
                    g.polyline(&[p.at, f.local(0.9, 0.0)], colour, g.v.px(0.1, 0.6), "");
                }
            }
        }
    }
    g.s.push_str("</g>\n");

    // 9. issues
    g.s.push_str("<g id=\"issues\">\n");
    issues(&mut g, &d.issues);
    g.s.push_str("</g>\n");

    legend(&mut g, d);
    g.s.push_str("</svg>\n");
    g.s
}

/// Sidewalks (outer) and verges (inner) of both sides.
fn side_strips(g: &mut Svg, a: &[V2], sec: &Section, op: &str) {
    for (side, sign) in [(0usize, -1.0), (1, 1.0)] {
        let sd = &sec.sides[side];
        let k = sec.kerb_offset(side);
        if sd.verge > 0.0 {
            let s = strip(a, sign * k, sign * (k + sd.verge));
            g.polygon(&s, walk_colour(sd.verge_surface), op);
        }
        if sd.sidewalk > 0.0 {
            let s = strip(a, sign * (k + sd.verge), sign * (k + sd.verge + sd.sidewalk));
            g.polygon(&s, walk_colour(sd.sidewalk_surface), op);
        }
    }
}

/// A painted line `at` (signed offset, + right) along `a`.
fn paint(g: &mut Svg, a: &[V2], at: f64, line: Line, colour: &str, short_dash: bool) {
    let w = g.v.px(0.15, 0.6);
    let (on, off) = if short_dash { (g.v.px(1.5, 1.5), g.v.px(1.5, 1.5)) } else { (g.v.px(3.0, 2.0), g.v.px(6.0, 3.0)) };
    let dashed = format!("stroke-dasharray=\"{on:.1} {off:.1}\"");
    match line {
        Line::None => {}
        Line::Dashed => g.polyline(&geom::offset(a, at), colour, w, &dashed),
        Line::Solid => g.polyline(&geom::offset(a, at), colour, w, ""),
        Line::Double => {
            g.polyline(&geom::offset(a, at - 0.12), colour, w, "");
            g.polyline(&geom::offset(a, at + 0.12), colour, w, "");
        }
        Line::SolidDashed => {
            g.polyline(&geom::offset(a, at - 0.12), colour, w, "");
            g.polyline(&geom::offset(a, at + 0.12), colour, w, &dashed);
        }
    }
}

/// Lane markings of a street: lanes back on the left of the axis, forward on the right.
fn markings(g: &mut Svg, a: &[V2], sec: &Section) {
    if a.len() < 2 || g.v.k < 0.8 {
        return;
    }
    let m = &sec.markings;
    let lw = sec.lane_width;
    let white = "#f6f6f2";
    let centre_colour = if m.yellow_centre { "#f2c200" } else { white };
    let (nb, nf) = (sec.lanes_back as f64, sec.lanes_fwd as f64);
    if sec.median_width > 0.0 {
        let half = sec.median_width * 0.5;
        // left carriageway from -half - nb·lw to -half; right from half to half + nf·lw
        for (n, start, sign) in [(nb, -half, -1.0), (nf, half, 1.0)] {
            if n == 0.0 {
                continue;
            }
            for i in 1..n as usize {
                paint(g, a, start + sign * lw * i as f64, m.lanes, white, false);
            }
            paint(g, a, start + sign * 0.2, m.edges, white, true);
            paint(g, a, start + sign * (n * lw - 0.2), m.edges, white, true);
        }
    } else {
        let x0 = -(nb + nf) * lw * 0.5;
        for i in 1..(nb + nf) as usize {
            let at = x0 + lw * i as f64;
            if i == nb as usize && nb > 0.0 && nf > 0.0 {
                paint(g, a, at, m.centre, centre_colour, false);
            } else {
                paint(g, a, at, m.lanes, white, false);
            }
        }
        if nb + nf > 0.0 {
            paint(g, a, x0 + 0.2, m.edges, white, true);
            paint(g, a, -x0 - 0.2, m.edges, white, true);
        }
    }
}

fn arrow(g: &mut Svg, f: Frame, len: f64, colour: &str) {
    let tip = f.local(len, 0.0);
    let w = g.v.px(0.25, 1.0);
    g.polyline(&[f.at, tip], colour, w, "stroke-linecap=\"round\"");
    let head = [f.local(len - 1.0, -0.6), tip, f.local(len - 1.0, 0.6)];
    g.polyline(&head, colour, w, "stroke-linejoin=\"round\" stroke-linecap=\"round\"");
}

fn issues(g: &mut Svg, is: &[Issue]) {
    let r = g.v.px(4.0, 9.0);
    let size = g.v.px(1.8, 10.0);
    for i in is {
        g.circle(i.at, r, &format!("fill=\"{ISSUE}\" fill-opacity=\"0.12\" stroke=\"{ISSUE}\" stroke-width=\"{:.1}\"", (r * 0.18).clamp(1.5, 4.0)));
        let at = i.at + V2::new(r / g.v.k * 0.8, r / g.v.k * 0.8);
        g.text(at, size, ISSUE, i.kind.name());
    }
}

/// The legend and a scale bar in the top left corner (fixed size in pixels).
fn legend(g: &mut Svg, d: &Design) {
    let rows: [(&str, &str); 12] = [
        (surface_colour(Surface::Asphalt), "roadway (asphalt)"),
        (surface_colour(Surface::Sett), "roadway (sett)"),
        (surface_colour(Surface::Gravel), "roadway (gravel)"),
        (walk_colour(Surface::PavingStones), "sidewalk"),
        (surface_colour(Surface::Grass), "verge / grass median"),
        (JUNCTION, "junction outline"),
        (ARM, "arm end (number)"),
        (PATH, "footpath"),
        ("#ffd21f", "lamp (line: facing)"),
        ("#4f9a45", "tree"),
        ("#7a4a22", "furniture"),
        (ISSUE, "issue"),
    ];
    let s = 13.0;
    let mut y = 10.0;
    let counts = crate::check::count(&d.issues);
    let issue_rows: Vec<String> = counts.iter().filter(|(_, n)| **n > 0).map(|(k, n)| format!("{}: {n}", k.name())).collect();
    let h = (rows.len() + issue_rows.len() + 2) as f64 * (s + 4.0) + 12.0;
    let _ = writeln!(g.s, "<g id=\"legend\" font-family=\"Helvetica,Arial,sans-serif\" font-size=\"{s}\"><rect x=\"6\" y=\"6\" width=\"190\" height=\"{h:.0}\" rx=\"4\" fill=\"#fff\" fill-opacity=\"0.88\" stroke=\"#999\"/>");
    for (c, t) in rows {
        let _ = writeln!(g.s, "<rect x=\"12\" y=\"{y:.0}\" width=\"{s}\" height=\"{s}\" fill=\"{c}\" stroke=\"#555\" stroke-width=\"0.5\"/><text x=\"{:.0}\" y=\"{:.0}\">{t}</text>", 12.0 + s + 6.0, y + s - 2.0);
        y += s + 4.0;
    }
    // scale bar: a round number of metres about 100 px long
    let m = [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0].into_iter().find(|m| m * g.v.k >= 80.0).unwrap_or(1000.0);
    let px = m * g.v.k;
    y += 6.0;
    let _ = writeln!(g.s, "<path d=\"M12 {y:.0} h{px:.1}\" stroke=\"#222\" stroke-width=\"3\"/><text x=\"{:.0}\" y=\"{:.0}\">{m} m</text>", 18.0 + px, y + 4.0);
    y += s + 4.0;
    for r in issue_rows {
        let _ = writeln!(g.s, "<text x=\"12\" y=\"{:.0}\" fill=\"{ISSUE}\">{r}</text>", y + s - 2.0);
        y += s + 4.0;
    }
    let _ = IssueKind::ALL;
    g.s.push_str("</g>\n");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::synth::*;

    #[test]
    fn draws_the_synthetic_town() {
        let mut t = town();
        // with an issue or two to see them drawn
        t.path(&[V2::new(-20.0, 90.0), V2::new(20.0, 92.0)], 0);
        t.d.issues = crate::check::check(&t.d);
        let view = Bbox { min: V2::new(-110.0, -110.0), max: V2::new(210.0, 150.0) };
        let svg = draw(&t.d, view, 6.0);
        assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
        assert!(svg.contains("PathOnRoad"));
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/roadnet-svg");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("synthetic.svg");
        std::fs::write(&f, svg).unwrap();
        let _ = std::process::Command::new("qlmanage").args(["-t", "-s", "2400", "-o"]).arg(&dir).arg(&f).output();
    }

    #[test]
    fn nothing_drawn_breaks_on_an_empty_design() {
        let s = draw(&Design::default(), Bbox { min: V2::ZERO, max: V2::splat(10.0) }, 2.0);
        assert!(s.contains("</svg>"));
    }
}
