//! Lanes of a kind put into a road's cross-section by the spline editor: a bike lane, a
//! parking lane and a tram track in the roadway.
//!
//! * A bike lane has a surface of its own colour with a bike painted on it every so often and
//!   a broad line along it; it gets no `[path]`: OMSI has no bikes, and its cars keep off it.
//! * A parking lane has the roadway's asphalt and a thin line, and no `[path]` either: the
//!   cars standing on it are a row of car parks the road type lays along it when a road of it
//!   is built (see [`crate::road_type_rows`]), as the Game logic tool's rows of car parks are.
//! * A tram track is two grooved rails set into the asphalt and a rail `[path]` (kind 2):
//!   laid on a car lane, whose own `[path]` stays (cars and trams share the lane, each on a
//!   path of its own kind, as the game links lanes by kind), or on a lane of its own, which
//!   cars may use too.
//!
//! A lane put in beside the others makes room for itself: what lies beyond the place it goes
//! in (a kerb, a footway, their lanes and height profiles) moves out by its width. Its parts are
//! written with a comment naming them ("Parking lane:"), so the kind is read back from the file.
//! The pictures it is drawn with are made here (`openMapper_*.bmp`, the lines as the junction
//! editor's markings, `mark_*.tga`) and saved beside the spline with it.

use crate::mark_spline::{Paint, PaintStyle};
use crate::road_maker::WHITE;
use crate::sli::edit::{self, tidy, Item, Selection, JOIN};
use crate::sli::{El, Height, Path, Pnt, Profile, Sli, Texture};

/// The kinds of lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Bike,
    Parking,
    Tram,
}

/// The comments the parts are written with (in the file, so not translated).
pub const BIKE: &str = "Bike lane";
pub const PARKING: &str = "Parking lane";
pub const TRAM: &str = "Tram track";
pub const LINE: &str = "Lane line";

/// The colour of a bike lane's surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Colour {
    #[default]
    Red,
    Green,
    /// Asphalt like the roadway's.
    Grey,
}

impl Colour {
    pub const EVERY: [Colour; 3] = [Colour::Red, Colour::Green, Colour::Grey];

    fn rgb(self) -> [u8; 3] {
        match self {
            Colour::Red => [164, 64, 54],
            Colour::Green => [62, 128, 76],
            Colour::Grey => [78, 78, 80],
        }
    }

    fn key(self) -> &'static str {
        match self {
            Colour::Red => "red",
            Colour::Green => "green",
            Colour::Grey => "grey",
        }
    }
}

/// The line along a lane, on its side towards the roadway.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Line {
    None,
    #[default]
    Solid,
    Dashed,
}

/// A lane to put in.
#[derive(Debug, Clone, PartialEq)]
pub struct Spec {
    pub kind: Kind,
    pub width: f64,
    /// Where it goes in across (m right of the spline's line), and to which side of that it
    /// lies (what lies beyond moves out by its width).
    pub at: f64,
    pub right: bool,
    /// The way its traffic runs (0 with the spline, 1 against it): a tram's path, and the way
    /// the bike painted on a bike lane faces.
    pub dir: i32,
    pub colour: Colour,
    /// A bike painted on a bike lane every 25 m.
    pub symbol: bool,
    pub line: Line,
    /// A tram track laid on this car lane (its `[path]`'s number), the two sharing it; None: a
    /// lane of its own.
    pub over: Option<usize>,
    /// A tram track on a lane of its own that cars drive on too.
    pub cars: bool,
}

impl Spec {
    /// A lane of a kind as it usually is.
    pub fn new(kind: Kind) -> Spec {
        let width = match kind {
            Kind::Bike => 1.85,
            Kind::Parking => 2.0,
            Kind::Tram => 3.0,
        };
        Spec { kind, width, at: 0.0, right: true, dir: 0, colour: Colour::Red, symbol: true, line: Line::Solid, over: None, cars: false }
    }

    /// The narrowest and widest such a lane is (m).
    pub fn widths(&self) -> (f64, f64) {
        match self.kind {
            Kind::Bike => (1.0, 3.0),
            Kind::Parking => (1.8, 6.0),
            Kind::Tram => (2.6, 4.5),
        }
    }
}

/// A picture a lane is drawn with, made here: its name in the `.sli`, and how it is drawn.
pub struct Picture {
    pub name: String,
    pub img: image::DynamicImage,
    /// `[matl_alpha]` (the lines: 2, see-through round the paint).
    pub alpha: Option<i32>,
}

impl Picture {
    /// Save it into `dir` (unless a file of its name is there: the same name is the same
    /// picture). Its path.
    pub fn save(&self, dir: &std::path::Path) -> std::io::Result<std::path::PathBuf> {
        std::fs::create_dir_all(dir)?;
        let to = dir.join(&self.name);
        if !to.is_file() {
            let img = if self.alpha.is_some() { self.img.clone() } else { image::DynamicImage::ImageRgb8(self.img.to_rgb8()) };
            img.save(&to).map_err(std::io::Error::other)?;
        }
        Ok(to)
    }
}

/// How far along the bike painted on a bike lane comes again (m).
pub const BIKE_PERIOD: f64 = 25.0;
/// The rails and the lines lie this far over the road, under nothing.
const LIFT: f64 = 0.01;
/// Standard gauge between the rails' inner edges, a grooved rail's head and the groove beside
/// it on the inside of the track (m).
const GAUGE: f64 = 1.435;
const HEAD: f64 = 0.065;
const GROOVE: f64 = 0.035;

/// A grain of asphalt: a little lighter or darker here and there.
fn grain(x: u32, y: u32) -> i32 {
    let h = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_mul(1_274_126_177);
    ((h >> 24) % 13) as i32 - 6
}

/// The surface of a bike lane: its colour, across (columns) and along `BIKE_PERIOD` metres
/// (rows), and with `symbol` a bike painted on it, its front the way the rows go.
pub fn bike_picture(colour: Colour, symbol: bool) -> Picture {
    let (w, h) = (64u32, 1024u32);
    let c = colour.rgb();
    let mut img = image::RgbImage::from_fn(w, h, |x, y| {
        let g = grain(x, y);
        image::Rgb([(c[0] as i32 + g).clamp(0, 255) as u8, (c[1] as i32 + g).clamp(0, 255) as u8, (c[2] as i32 + g).clamp(0, 255) as u8])
    });
    if symbol {
        // a bike seen from the side, laid on the road along it: metres across the lane (as
        // painted on one 1.85 m wide) and along from the middle of the picture
        let (lane, len) = (1.85, BIKE_PERIOD);
        let r = 0.33;
        let (rear, front) = ((-0.02, -0.55), (-0.02, 0.55));
        let crank = (-0.02, -0.05);
        let saddle = (0.40, -0.17);
        let bar = (0.42, 0.40);
        let bars: [((f64, f64), (f64, f64)); 7] = [(rear, crank), (crank, saddle), (saddle, bar), (bar, front), (rear, saddle), (crank, (0.36, 0.36)), ((0.40, -0.30), (0.40, -0.05))];
        let seg = |p: (f64, f64), a: (f64, f64), b: (f64, f64)| {
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
            ((p.0 - a.0 - t * dx).powi(2) + (p.1 - a.1 - t * dy).powi(2)).sqrt()
        };
        let paint = |p: (f64, f64)| {
            let ring = |o: (f64, f64)| (((p.0 - o.0).powi(2) + (p.1 - o.1).powi(2)).sqrt() - r).abs();
            ring(rear) < 0.035 || ring(front) < 0.035 || bars.iter().any(|(a, b)| seg(p, *a, *b) < 0.03)
        };
        for y in 0..h {
            for x in 0..w {
                // (four samples a pixel, for soft edges)
                let mut on = 0;
                for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let a = (x as f64 + sx) / w as f64 * lane - lane / 2.0;
                    let b = (y as f64 + sy) / h as f64 * len - len / 2.0;
                    on += paint((a, b)) as u32;
                }
                if on > 0 {
                    let p = img.get_pixel_mut(x, y);
                    for (k, ch) in p.0.iter_mut().enumerate() {
                        *ch = (*ch as u32 + (WHITE[k] as u32).saturating_sub(*ch as u32) * on / 4) as u8;
                    }
                }
            }
        }
    }
    Picture { name: format!("openMapper_bike_{}{}.bmp", colour.key(), if symbol { "_bike" } else { "" }), img: image::DynamicImage::ImageRgb8(img), alpha: None }
}

/// Plain asphalt, for a lane where the road has none to run on.
pub fn asphalt_picture() -> Picture {
    let img = image::RgbImage::from_fn(64, 64, |x, y| {
        let g = 74 + grain(x, y);
        image::Rgb([g as u8, g as u8, (g + 2) as u8])
    });
    Picture { name: "openMapper_asphalt.bmp".into(), img: image::DynamicImage::ImageRgb8(img), alpha: None }
}

/// A grooved rail seen from above: the steel of its head from u 0, the dark groove to u 1,
/// each as wide as it is, so a strip from the rail's outer edge to the groove's inner edge
/// shows both.
pub fn groove_picture() -> Picture {
    let (w, h) = (20u32, 4u32);
    let head = (w as f64 * HEAD / (HEAD + GROOVE)).round() as u32;
    let img = image::RgbImage::from_fn(w, h, |x, _| if x < head { image::Rgb([180, 184, 188]) } else { image::Rgb([36, 34, 34]) });
    Picture { name: "openMapper_rail_groove.bmp".into(), img: image::DynamicImage::ImageRgb8(img), alpha: None }
}

/// The paint of a lane's line.
fn line_paint(kind: Kind, line: Line) -> Option<Paint> {
    let style = match line {
        Line::None => return None,
        Line::Solid => PaintStyle::Solid,
        Line::Dashed => PaintStyle::Dashed,
    };
    // (a broad line beside a bike lane, 1 m dashes with 1 m gaps where cars may cross it)
    let width = if kind == Kind::Bike { 0.25 } else { 0.12 };
    Some(Paint { style, color: WHITE, width, dash: 1.0, gap: 1.0 })
}

/// The picture of a line, see-through round the paint.
fn line_picture(p: &Paint) -> Picture {
    Picture { name: format!("{}.tga", p.stem()), img: image::DynamicImage::ImageRgba8(p.picture()), alpha: Some(2) }
}

/// Texture `pic` of the spline: the one of its name, else a new one. `adopt` makes the file
/// (and gives the name it is written under).
fn texture(s: &mut Sli, pic: &Picture, adopt: &mut dyn FnMut(&Picture) -> String) -> usize {
    let name = adopt(pic);
    if let Some(i) = s.textures.iter().position(|t| t.name().eq_ignore_ascii_case(&name)) {
        return i;
    }
    s.textures.push(El::new(Texture { file: name, alpha: pic.alpha, ..Default::default() }));
    s.textures.len() - 1
}

/// Make room for a lane `w` wide at `at` across: what lies beyond it (right of it with
/// `right`, else left) moves out by `w`. A strip's corner at `at` itself moves when the strip
/// lies beyond (a kerb standing there), and stays when it lies this side (the roadway's edge).
/// A height profile reaching across `at` is stretched over the new lane.
pub fn make_room(s: &mut Sli, at: f64, w: f64, right: bool) {
    cut_at(s, at);
    let d = if right { w } else { -w };
    let beyond = |x: f64| if right { x > at + JOIN } else { x < at - JOIN };
    let lies_beyond = |mean: f64| if right { mean >= at - JOIN } else { mean <= at + JOIN };
    for p in s.profiles.iter_mut() {
        if p.pts.is_empty() {
            continue;
        }
        let mean = p.pts.iter().map(|q| q.x).sum::<f64>() / p.pts.len() as f64;
        let side = lies_beyond(mean);
        if !p.pts.iter().any(|q| beyond(q.x) || (side && (q.x - at).abs() <= JOIN)) {
            continue;
        }
        for q in p.pts.iter_mut() {
            if beyond(q.x) || (side && (q.x - at).abs() <= JOIN) {
                q.x = tidy(q.x + d);
            }
        }
    }
    for l in s.paths.iter_mut().filter(|l| beyond(l.x)) {
        l.x = tidy(l.x + d);
    }
    for h in s.heights.iter_mut() {
        let side = lies_beyond((h.x0 + h.x1) / 2.0);
        let (x0, x1) = (h.x0, h.x1);
        if beyond(x0) || (side && (x0 - at).abs() <= JOIN) {
            h.x0 = tidy(x0 + d);
        }
        if beyond(x1) || (side && (x1 - at).abs() <= JOIN) {
            h.x1 = tidy(x1 + d);
        }
    }
    for hole in s.holes.iter_mut() {
        if hole.pts.iter().any(|p| beyond(p[0])) {
            for p in hole.pts.iter_mut().filter(|p| beyond(p[0])) {
                p[0] = tidy(p[0] + d);
            }
        }
    }
}

/// Every strip that runs across `at` cut in two there (a corner put in where a face crosses
/// it): what lies either side of it is a strip of its own, to move or to stay.
fn cut_at(s: &mut Sli, at: f64) {
    let mut more = Vec::new();
    for p in s.profiles.iter_mut() {
        let mut i = 0;
        while i + 1 < p.pts.len() {
            let (a, b) = (p.pts[i], p.pts[i + 1]);
            if (a.x < at - JOIN && b.x > at + JOIN) || (a.x > at + JOIN && b.x < at - JOIN) {
                let t = (at - a.x) / (b.x - a.x);
                p.pts.insert(i + 1, Pnt { x: tidy(at), h: tidy(a.h + (b.h - a.h) * t), u: tidy(a.u + (b.u - a.u) * t), v: a.v + (b.v - a.v) * t });
            }
            i += 1;
        }
        let cuts: Vec<usize> = (1..p.pts.len().saturating_sub(1)).filter(|&i| (p.pts[i].x - at).abs() <= JOIN).collect();
        if cuts.is_empty() {
            continue;
        }
        let pts = p.pts.clone();
        let mut ends = vec![0];
        ends.extend(cuts);
        ends.push(pts.len() - 1);
        p.pts = pts[ends[0]..=ends[1]].to_vec();
        for w in ends[1..].windows(2) {
            let mut piece = p.fresh();
            piece.pts = pts[w[0]..=w[1]].to_vec();
            more.push(piece);
        }
    }
    s.profiles.extend(more);
}

/// The roadway's edge on one side: the far end of the level faces the outermost car lane on
/// that side stands on (where the kerb starts). Without car lanes, the spline's line.
pub fn roadway_edge(s: &Sli, right: bool) -> f64 {
    let cars = s.paths.iter().filter(|p| p.kind == 0);
    let Some(lane) = (if right { cars.max_by(|a, b| a.x.total_cmp(&b.x)) } else { cars.min_by(|a, b| a.x.total_cmp(&b.x)) }) else { return 0.0 };
    // the level faces at the lane's height, as (left, right)
    let level: Vec<(f64, f64)> = s
        .profiles
        .iter()
        .flat_map(|p| p.pts.windows(2).map(|w| (w[0], w[1])).collect::<Vec<_>>())
        .filter(|(a, b)| (a.x - b.x).abs() > 0.01 && (a.h - lane.h).abs() < 0.005 && (b.h - lane.h).abs() < 0.005)
        .map(|(a, b)| (a.x.min(b.x), a.x.max(b.x)))
        .collect();
    let Some(&(mut lo, mut hi)) = level.iter().find(|(a, b)| lane.x >= a - JOIN && lane.x <= b + JOIN) else { return tidy(lane.x + if right { lane.width / 2.0 } else { -lane.width / 2.0 }) };
    // (on along the faces that go on from it at that height)
    loop {
        let next = if right { level.iter().find(|(a, b)| (a - hi).abs() <= JOIN && *b > hi + JOIN).map(|f| f.1) } else { level.iter().find(|(a, b)| (b - lo).abs() <= JOIN && *a < lo - JOIN).map(|f| f.0) };
        match next {
            Some(x) if right => hi = x,
            Some(x) => lo = x,
            None => break,
        }
    }
    if right { hi } else { lo }
}

/// The roadway's asphalt for a lane `w` wide: a texture of the faces at `x` across with its
/// scale there (u per metre), the piece of it round the middle of the car lane nearest `x`
/// (no line runs there): (texture, u at the lane's start, u at its end, v). None: no face.
fn roadway_piece(s: &Sli, x: f64, w: f64) -> Option<(usize, f64, f64, f64)> {
    let lane = s.paths.iter().filter(|p| p.kind == 0).min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs())).map(|p| p.x).unwrap_or(x);
    let face_at = |x: f64| {
        s.profiles.iter().find_map(|p| {
            p.pts.windows(2).find_map(|q| {
                let (a, b) = if q[0].x <= q[1].x { (q[0], q[1]) } else { (q[1], q[0]) };
                (b.x - a.x > 0.01 && (b.h - a.h).abs() < 0.005 && x >= a.x - JOIN && x <= b.x + JOIN).then_some((p.tex, a, b))
            })
        })
    };
    let (tex, a, b) = face_at(lane).or_else(|| face_at(x))?;
    let per = (b.u - a.u) / (b.x - a.x);
    let mid = a.u + (lane - a.x) * per;
    // (a piece of the texture as long as the lane is wide at that scale, kept inside it)
    let len = (w * per).abs();
    let lo = (mid - len / 2.0).clamp(0.0, (1.0 - len).max(0.0));
    let (u0, u1) = if per >= 0.0 { (lo, lo + len) } else { (lo + len, lo) };
    Some((tex, tidy(u0), tidy(u1), a.v))
}

/// A strip of one face from `x0` to `x1` (left to right: it faces up) at height `h`.
fn strip(tex: usize, x0: f64, x1: f64, h: f64, u0: f64, u1: f64, v: f64) -> Profile {
    Profile { tex, pts: vec![Pnt { x: tidy(x0), h: tidy(h), u: u0, v }, Pnt { x: tidy(x1), h: tidy(h), u: u1, v }] }
}

/// The two rails of a track at `x` across, set into a road at height `h`.
fn rails(s: &mut Sli, x: f64, h: f64, adopt: &mut dyn FnMut(&Picture) -> String) -> Selection {
    let t = texture(s, &groove_picture(), adopt);
    let g = GAUGE / 2.0;
    let h = h + LIFT;
    let mut sel = Selection::new();
    for p in [strip(t, x - g - HEAD, x - g + GROOVE, h, 0.0, 1.0, 0.2), strip(t, x + g - GROOVE, x + g + HEAD, h, 1.0, 0.0, 0.2)] {
        s.profiles.push(El::noted(p, TRAM));
        sel.insert(Item::Face(s.profiles.len() - 1, 0));
    }
    sel
}

/// Put lane `spec` into the cross-section. `adopt` makes a picture's file and gives the name
/// it is written under. Returns what was made, selected.
pub fn add(s: &mut Sli, spec: &Spec, adopt: &mut dyn FnMut(&Picture) -> String) -> Selection {
    let w = spec.width.max(0.5);
    // a track laid on a car lane: the lane stays, the rails and a rail path come onto it
    if spec.kind == Kind::Tram && let Some(k) = spec.over.filter(|k| s.paths.get(*k).is_some_and(|p| p.kind == 0)) {
        let car = s.paths[k].v.clone();
        let mut sel = rails(s, car.x, car.h, adopt);
        s.paths.push(El::new(Path { kind: 2, x: car.x, h: car.h, width: GAUGE, dir: car.dir, extra: None }));
        sel.insert(Item::Path(s.paths.len() - 1));
        return sel;
    }
    // the road's height this side of the place, and its asphalt there
    let inside = if spec.right { spec.at - 0.05 } else { spec.at + 0.05 };
    let h = edit::surface_at(s, inside);
    let piece = roadway_piece(s, inside, w);
    make_room(s, spec.at, w, spec.right);
    let (x0, x1) = if spec.right { (spec.at, spec.at + w) } else { (spec.at - w, spec.at) };
    let mid = (x0 + x1) / 2.0;
    let mut sel = Selection::new();
    let surface = match spec.kind {
        Kind::Bike => {
            let t = texture(s, &bike_picture(spec.colour, spec.symbol), adopt);
            // (the bike faces the way the lane is ridden)
            let v = if spec.dir == 1 { -1.0 / BIKE_PERIOD } else { 1.0 / BIKE_PERIOD };
            El::noted(strip(t, x0, x1, h, 0.0, 1.0, tidy(v)), BIKE)
        }
        Kind::Parking | Kind::Tram => {
            let (t, u0, u1, v) = match piece {
                Some(p) => p,
                None => (texture(s, &asphalt_picture(), adopt), 0.0, tidy(w / 3.0), 0.2),
            };
            let p = strip(t, x0, x1, h, u0, u1, v);
            if spec.kind == Kind::Parking { El::noted(p, PARKING) } else { El::new(p) }
        }
    };
    s.profiles.push(surface);
    sel.insert(Item::Face(s.profiles.len() - 1, 0));
    // where vehicles and people stand, unless a height profile is there already
    if !s.heights.iter().any(|q| mid >= q.x0.min(q.x1) - JOIN && mid <= q.x0.max(q.x1) + JOIN) {
        s.heights.push(El::new(Height { x0: tidy(x0), x1: tidy(x1), h0: h, h1: h }));
    }
    // its line, on its side towards the roadway
    if spec.kind != Kind::Tram && let Some(paint) = line_paint(spec.kind, spec.line) {
        let t = texture(s, &line_picture(&paint), adopt);
        let rib = paint.ribbon() as f64;
        let (a, b) = if spec.right { (x0, x0 + rib) } else { (x1 - rib, x1) };
        s.profiles.push(El::noted(strip(t, a, b, h + LIFT, 0.0, 1.0, tidy(1.0 / paint.period() as f64)), LINE));
        sel.insert(Item::Face(s.profiles.len() - 1, 0));
    }
    if spec.kind == Kind::Tram {
        sel.extend(rails(s, mid, h, adopt));
        s.paths.push(El::new(Path { kind: 2, x: tidy(mid), h, width: GAUGE, dir: spec.dir, extra: None }));
        sel.insert(Item::Path(s.paths.len() - 1));
        if spec.cars {
            s.paths.push(El::new(Path { kind: 0, x: tidy(mid), h, width: tidy(w * 0.9), dir: spec.dir, extra: None }));
            sel.insert(Item::Path(s.paths.len() - 1));
        }
    }
    sel
}

/// A lane of a kind found in a cross-section by the comments its parts were written with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Found {
    pub kind: Kind,
    pub x0: f64,
    pub x1: f64,
    /// The height of its surface.
    pub h: f64,
}

/// The lanes of a kind a cross-section has: its bike and parking lanes by their surfaces, its
/// tram tracks by their rails (a pair each).
pub fn lanes_of(s: &Sli) -> Vec<Found> {
    let mut out = Vec::new();
    let mut rails: Vec<(f64, f64, f64)> = Vec::new();
    for p in &s.profiles {
        let Some(label) = p.label() else { continue };
        let kind = if label.eq_ignore_ascii_case(BIKE) {
            Kind::Bike
        } else if label.eq_ignore_ascii_case(PARKING) {
            Kind::Parking
        } else if label.eq_ignore_ascii_case(TRAM) || label.eq_ignore_ascii_case("Tram lane") {
            Kind::Tram
        } else {
            continue;
        };
        let x0 = p.pts.iter().map(|q| q.x).fold(f64::INFINITY, f64::min);
        let x1 = p.pts.iter().map(|q| q.x).fold(f64::NEG_INFINITY, f64::max);
        let h = p.pts.iter().map(|q| q.h).fold(f64::NEG_INFINITY, f64::max);
        if !x0.is_finite() {
            continue;
        }
        if kind == Kind::Tram {
            rails.push((x0, x1, h - LIFT));
        } else {
            out.push(Found { kind, x0, x1, h });
        }
    }
    rails.sort_by(|a, b| a.0.total_cmp(&b.0));
    for pair in rails.chunks(2).filter(|c| c.len() == 2) {
        out.push(Found { kind: Kind::Tram, x0: pair[0].0, x1: pair[1].1, h: tidy(pair[0].2) });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::road_maker::RoadSpec;

    /// A road of the road maker: a footway each side (3 m), a lane each way, a 7 m roadway.
    fn street() -> Sli {
        let spec = RoadSpec { roadway_tex: "asph.bmp".into(), footway_tex: "side.bmp".into(), ..Default::default() };
        Sli::parse(&spec.sli().replace('\n', "\r\n"))
    }

    /// The pictures made, by name (as they would be saved beside the spline).
    fn adopt(made: &mut Vec<String>) -> impl FnMut(&Picture) -> String + '_ {
        move |p: &Picture| {
            made.push(p.name.clone());
            p.name.clone()
        }
    }

    /// The file as written, read as OMSI reads it.
    fn as_omsi(s: &Sli) -> omsi_scenery::Spline {
        let dir = std::env::temp_dir().join(format!("om-road-kinds-{}-{}", std::process::id(), s.profiles.len()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("road.sli");
        std::fs::write(&p, s.to_bytes()).unwrap();
        let read = omsi_scenery::Spline::load(&p).unwrap();
        let _ = std::fs::remove_dir_all(dir);
        read
    }

    #[test]
    fn a_bike_lane_goes_in_at_the_roadways_edge_and_the_footway_moves_out() {
        let mut s = street();
        assert_eq!(roadway_edge(&s, true), 3.5);
        assert_eq!(roadway_edge(&s, false), -3.5);
        let walk_before = s.paths.iter().find(|p| p.kind == 1 && p.x > 0.0).unwrap().x;
        let paths_before = s.paths.len();
        let mut made = Vec::new();
        let spec = Spec { at: 3.5, ..Spec::new(Kind::Bike) };
        let sel = add(&mut s, &spec, &mut adopt(&mut made));
        assert!(!sel.is_empty());
        // no path: nothing drives on it
        assert_eq!(s.paths.len(), paths_before);
        // the footway, its kerb and its walkers 1.85 m further out, the roadway as it was
        assert!((s.paths.iter().find(|p| p.kind == 1 && p.x > 0.0).unwrap().x - (walk_before + 1.85)).abs() < 1e-9);
        let right = s.profiles.iter().flat_map(|p| p.pts.iter()).map(|q| q.x).fold(f64::MIN, f64::max);
        assert!((right - (3.5 + 1.85 + 3.0)).abs() < 1e-9, "{right}");
        assert!(s.profiles.iter().any(|p| p.pts.iter().any(|q| q.x == 3.5 && q.h == 0.1)), "the roadway still ends at 3.5");
        // its surface at the roadway's height, its colour with the bike, and a broad line on
        // its side towards the roadway
        let found = lanes_of(&s);
        assert_eq!(found, vec![Found { kind: Kind::Bike, x0: 3.5, x1: 5.35, h: 0.1 }]);
        assert!(made.iter().any(|n| n == "openMapper_bike_red_bike.bmp"));
        let line = s.profiles.iter().find(|p| p.label() == Some(LINE)).unwrap();
        assert_eq!(line.pts[0].x, 3.5);
        assert!(line.pts[0].h > 0.1);
        let t = &s.textures[line.tex];
        assert!(t.file.ends_with(".tga") && t.alpha == Some(2), "{t:?}");
        // the roadway's edge on this side is the bike lane's now (a parking lane goes beyond it)
        assert_eq!(roadway_edge(&s, true), 5.35);
        // written and read again: the kind is known by its comment, and OMSI reads it whole
        let back = Sli::parse(&s.to_text());
        assert_eq!(lanes_of(&back), found);
        let omsi = as_omsi(&s);
        assert_eq!(omsi.paths.len(), paths_before);
        assert_eq!(omsi.profiles.len(), s.profiles.len());
        assert!(omsi.textures.iter().any(|t| t.file.ends_with(".tga") && t.alpha == 2));
    }

    #[test]
    fn a_parking_lane_on_the_left_has_the_roadways_asphalt_and_no_path() {
        let mut s = street();
        let paths_before = s.paths.len();
        let spec = Spec { at: -3.5, right: false, ..Spec::new(Kind::Parking) };
        let mut made = Vec::new();
        add(&mut s, &spec, &mut adopt(&mut made));
        assert_eq!(s.paths.len(), paths_before);
        let left = s.profiles.iter().flat_map(|p| p.pts.iter()).map(|q| q.x).fold(f64::MAX, f64::min);
        assert!((left - (-3.5 - 2.0 - 3.0)).abs() < 1e-9, "{left}");
        let lane = s.profiles.iter().find(|p| p.label() == Some(PARKING)).unwrap();
        // the roadway's texture, a lane's width of it from round the middle of the left lane
        assert_eq!(lane.tex, 0);
        assert!((lane.pts[1].u - lane.pts[0].u - 2.0 / 7.0).abs() < 1e-4 && lane.pts[0].u >= 0.0, "{:?}", lane.pts);
        // (no picture made for it but its line)
        assert!(made.iter().all(|n| n.starts_with("mark_")), "{made:?}");
        // a height profile under it
        assert!(s.heights.iter().any(|h| h.x0.min(h.x1) <= -4.5 + 1e-9 && h.x0.max(h.x1) >= -4.5 - 1e-9 && h.h0 == 0.1));
        let found = lanes_of(&Sli::parse(&s.to_text()));
        assert_eq!(found, vec![Found { kind: Kind::Parking, x0: -5.5, x1: -3.5, h: 0.1 }]);
        // its car parks: in the middle of it, facing the way the left lane runs (against the spline)
        assert_eq!(crate::road_type_rows::parking_lanes(&s), vec![(-4.5, 0.1, 1)]);
    }

    #[test]
    fn a_tram_track_on_a_car_lane_shares_it_and_one_of_its_own_can_take_cars_too() {
        let mut s = street();
        let car = s.paths.iter().position(|p| p.kind == 0 && p.x > 0.0).unwrap();
        let (x, dir) = (s.paths[car].x, s.paths[car].dir);
        let before = s.profiles.len();
        let spec = Spec { over: Some(car), ..Spec::new(Kind::Tram) };
        let mut made = Vec::new();
        add(&mut s, &spec, &mut adopt(&mut made));
        // the car lane stays, a rail path on it the same way, two rails set into the road
        assert_eq!(s.paths[car].kind, 0);
        let rail = s.paths.last().unwrap();
        assert_eq!((rail.kind, rail.x, rail.dir), (2, x, dir));
        assert_eq!(s.profiles.len(), before + 2);
        let found = lanes_of(&Sli::parse(&s.to_text()));
        assert_eq!(found.len(), 1);
        assert!((found[0].x0 - (x - GAUGE / 2.0 - HEAD)).abs() < 1e-9 && (found[0].x1 - (x + GAUGE / 2.0 + HEAD)).abs() < 1e-9);
        assert_eq!(made, vec!["openMapper_rail_groove.bmp"], "one picture for both rails");
        assert_eq!(s.textures.iter().filter(|t| t.file == "openMapper_rail_groove.bmp").count(), 1, "one texture for both rails");
        // a track of its own in the middle of the road, against the spline, cars on it too
        let n = s.paths.len();
        let spec = Spec { at: 0.0, right: true, dir: 1, cars: true, ..Spec::new(Kind::Tram) };
        add(&mut s, &spec, &mut adopt(&mut made));
        assert_eq!(s.paths.len(), n + 2);
        let (r, c) = (&s.paths[n], &s.paths[n + 1]);
        assert_eq!((r.kind, r.x, r.dir, c.kind, c.x, c.dir), (2, 1.5, 1, 0, 1.5, 1));
        // the lanes right of the middle moved out by the track's width
        assert_eq!(s.paths[car].x, x + 3.0);
        let omsi = as_omsi(&s);
        assert_eq!(omsi.paths.iter().filter(|p| p.kind == 2).count(), 2);
        assert_eq!(lanes_of(&s).iter().filter(|l| l.kind == Kind::Tram).count(), 2);
    }

    #[test]
    fn the_pictures_are_made() {
        let bike = bike_picture(Colour::Green, true).img.to_rgb8();
        // white paint somewhere on it, the lane's colour elsewhere
        assert!(bike.pixels().any(|p| p.0[0] > 200 && p.0[1] > 200));
        assert!(bike.get_pixel(2, 2).0[1] > bike.get_pixel(2, 2).0[0]);
        let plain = bike_picture(Colour::Green, false).img.to_rgb8();
        assert!(!plain.pixels().any(|p| p.0[0] > 200));
        let g = groove_picture().img.to_rgb8();
        assert!(g.get_pixel(0, 0).0[0] > 150 && g.get_pixel(19, 0).0[0] < 50);
        let dir = std::env::temp_dir().join(format!("om-road-kinds-pics-{}", std::process::id()));
        let line = line_picture(&line_paint(Kind::Bike, Line::Dashed).unwrap());
        let p = line.save(&dir).unwrap();
        assert!(p.is_file() && line.name.ends_with(".tga"));
        assert!(bike_picture(Colour::Red, true).save(&dir).unwrap().is_file());
        let _ = std::fs::remove_dir_all(dir);
    }
}
