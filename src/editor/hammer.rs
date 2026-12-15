//! Tools as Hammer (Source 2's level editor) has them: hiding with H, Shift+H and Ctrl+H,
//! copies of the selection with an offset (Paste special), a random spread of turns, tilts,
//! sizes and places, a cordon box the view is cut down to, and selection sets. The hiding, the
//! cordon and the sets are the view's and the session's: nothing of them is written into the
//! map.

use std::collections::HashSet;

use super::*;

/// What the Hammer tools keep between frames.
#[derive(Debug, Clone, Default)]
pub struct HammerState {
    pub cordon: Cordon,
    /// The Paste special window's numbers while it is open: its copies are drawn as ghosts.
    pub array_preview: Option<ArraySpec>,
    /// Selection sets: a name and what it holds (until the map is closed).
    pub sets: Vec<(String, Vec<Sel>)>,
}

/// A box on the map outside which nothing is drawn or picked (Hammer's cordon). It is only a
/// way of looking: the map is not changed and is saved whole.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cordon {
    /// The box is in force.
    pub on: bool,
    pub min: DVec2,
    pub max: DVec2,
    /// A new box being drawn: waiting for its first corner (`Some(None)`), or the first corner
    /// put down and the second following the cursor.
    pub drawing: Option<Option<DVec2>>,
    /// The tiles drawn were cut down to the box last frame (the app puts them back when it
    /// goes).
    pub applied: bool,
}

impl Cordon {
    /// The box between two corners, in force.
    pub fn set(&mut self, a: DVec2, b: DVec2) {
        self.min = a.min(b);
        self.max = a.max(b);
        self.on = self.has_box();
    }

    pub fn has_box(&self) -> bool {
        self.max.x - self.min.x > 0.5 && self.max.y - self.min.y > 0.5
    }

    /// The view is cut down to the box.
    pub fn active(&self) -> bool {
        self.on && self.has_box()
    }

    /// A point is inside the box (everything is while it is not in force).
    pub fn keeps(&self, p: DVec2) -> bool {
        !self.active() || (p.x >= self.min.x && p.x <= self.max.x && p.y >= self.min.y && p.y <= self.max.y)
    }

    /// Some of tile `k` is inside the box.
    pub fn keeps_tile(&self, k: TileKey) -> bool {
        if !self.active() {
            return true;
        }
        let o = tile_origin(k);
        let e = o + DVec2::splat(tile_size());
        // (a tile only touching the box's edge is not reached)
        o.x < self.max.x && e.x > self.min.x && o.y < self.max.y && e.y > self.min.y
    }

    /// All of tile `k` is inside the box.
    pub fn whole_tile(&self, k: TileKey) -> bool {
        if !self.active() {
            return true;
        }
        let o = tile_origin(k);
        let e = o + DVec2::splat(tile_size());
        o.x >= self.min.x && e.x <= self.max.x && o.y >= self.min.y && e.y <= self.max.y
    }

    /// The tiles to draw: those of `all` (or of `streamed`, when only the tiles round the
    /// camera are loaded) that the box reaches.
    pub fn live_tiles(&self, all: impl Iterator<Item = TileKey>, streamed: Option<&HashSet<TileKey>>) -> HashSet<TileKey> {
        match streamed {
            Some(s) => s.iter().copied().filter(|k| self.keeps_tile(*k)).collect(),
            None => all.filter(|k| self.keeps_tile(*k)).collect(),
        }
    }
}

/// The numbers of Paste special: how many copies, how far each is from the one before, how
/// much more it is turned and grown, and whether they follow a road.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArraySpec {
    pub copies: usize,
    /// East, north and up (m), from one copy to the next.
    pub offset: DVec3,
    /// Degrees each copy is turned more than the one before (round its own middle).
    pub turn: f64,
    /// How much bigger each copy is than the one before (0.1: a tenth). Objects only.
    pub scale_step: f64,
    /// Along the road: the selected road, else the nearest one, this many metres apart; the
    /// copies turn as the road does (the offset's height still lifts them).
    pub along_road: Option<f64>,
}

impl Default for ArraySpec {
    fn default() -> Self {
        ArraySpec { copies: 5, offset: DVec3::new(10.0, 0.0, 0.0), turn: 0.0, scale_step: 0.0, along_road: None }
    }
}

/// Where one copy goes: its middle, how far it is turned and lifted, its size.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArrayPlace {
    pub centre: DVec2,
    pub turn: f64,
    pub lift: f64,
    pub scale: f64,
}

/// The most copies Paste special makes at once.
pub const ARRAY_MAX: usize = 1000;

/// What Paste special copies (the road it follows is left out) and where each copy goes.
/// Empty when there is nothing to copy or no road to follow.
pub fn array_plan(doc: &Document, sels: &[Sel], spec: &ArraySpec) -> (Vec<Sel>, Vec<ArrayPlace>) {
    let n = spec.copies.min(ARRAY_MAX);
    let Some(step) = spec.along_road else {
        let Some(c) = selection::centre(doc, sels) else { return (Vec::new(), Vec::new()) };
        let places = (1..=n).map(|i| ArrayPlace { centre: c + spec.offset.truncate() * i as f64, turn: spec.turn * i as f64, lift: spec.offset.z * i as f64, scale: grown(spec.scale_step, i) }).collect();
        return (sels.to_vec(), places);
    };
    // (a road in the selection is the one followed, not copied; else the nearest)
    let guide = sels.iter().find_map(|s| if let Sel::Spline(k, id) = *s { Some((k, id)) } else { None });
    let copied: Vec<Sel> = if guide.is_some() { sels.iter().copied().filter(|s| !matches!(s, Sel::Spline(..))).collect() } else { sels.to_vec() };
    let Some(c) = selection::centre(doc, &copied) else { return (Vec::new(), Vec::new()) };
    let Some(walk) = road_walk(doc, guide, c, step.max(0.1), n) else { return (copied, Vec::new()) };
    let (p0, h0) = walk[0];
    let lateral = c - p0;
    let places = walk
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, (p, h))| {
            let turn = roads::norm_deg(h - h0 + spec.turn * i as f64);
            // (it keeps its side of the road and its distance from it)
            let centre = *p + selection::turn_point(p0 + lateral, p0, h - h0) - p0;
            ArrayPlace { centre, turn: if turn > 180.0 { turn - 360.0 } else { turn }, lift: spec.offset.z * i as f64, scale: grown(spec.scale_step, i) }
        })
        .collect();
    (copied, places)
}

/// The size of copy `i` growing `step` a copy (never below a twentieth).
fn grown(step: f64, i: usize) -> f64 {
    (1.0 + step * i as f64).max(0.05)
}

/// Points `step` apart along a road, from the point on it nearest `from` on: `guide`, else the
/// nearest road within 60 m. The road runs on into the pieces joined at its end. The first is
/// where it starts; (point, heading) each; at most `n` more.
fn road_walk(doc: &Document, guide: Option<(TileKey, i64)>, from: DVec2, step: f64, n: usize) -> Option<Vec<(DVec2, f64)>> {
    let mut best: Option<(f64, TileKey, i64, f64)> = None;
    let mut look = |k: TileKey, s: &omsi_map::MapSpline| {
        let org = tile_origin(k);
        if let Some((along, side)) = selection::on_spline(s, org, from) {
            if best.is_none_or(|b| side.abs() < b.0) {
                best = Some((side.abs(), k, s.id, along));
            }
        }
    };
    match guide {
        Some((k, id)) => look(k, doc.spline(k, id)?),
        None => {
            for (k, t) in &doc.tiles {
                let org = tile_origin(*k);
                for s in t.tile.splines.iter().filter(|s| !s.deleted && s.length > 0.0) {
                    if (org + DVec2::new(s.pos[0], s.pos[1]) - from).length() > s.length + 60.0 {
                        continue;
                    }
                    look(*k, s);
                }
            }
        }
    }
    let (side, k, id, along) = best?;
    if guide.is_none() && side > 60.0 {
        return None;
    }
    let mut out = Vec::new();
    let (mut k, mut s) = (k, doc.spline(k, id)?);
    let mut at = along;
    let mut seen = 0;
    while out.len() <= n {
        while at > s.length + 1e-9 {
            if s.next_id == 0 || seen > 10_000 {
                return Some(out);
            }
            let Some((nk, ns)) = doc.find_spline(s.next_id) else { return Some(out) };
            at -= s.length;
            (k, s) = (nk, ns);
            seen += 1;
        }
        let c = omsi_geometry::SplineCurve::from_map(s, tile_origin(k));
        out.push((c.point_at(at).truncate(), c.heading_at(at)));
        at += step;
    }
    Some(out)
}

/// The numbers of Randomize: each object is turned, tilted, grown and moved by its own random
/// amount within these.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RandomSpec {
    /// Heading: up to this many degrees either way.
    pub yaw: f64,
    /// Size: between these (1 and 1: left as it is).
    pub scale: (f64, f64),
    /// Lean forward and to the side: up to this many degrees either way.
    pub tilt: f64,
    /// Moved up to this many metres east and north.
    pub jitter: f64,
    pub seed: u64,
}

impl Default for RandomSpec {
    fn default() -> Self {
        RandomSpec { yaw: 180.0, scale: (1.0, 1.0), tilt: 0.0, jitter: 0.0, seed: 1 }
    }
}

/// A number in -1..1 for object `id`, `what` of it and `seed` (the same every time: a test can
/// count on it, and a different seed is another throw).
fn spread(seed: u64, id: i64, what: u64) -> f64 {
    let mut x = seed ^ (id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ what.wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^= x >> 31;
    (x >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
}

/// Every thing on the map: objects, those hanging on others, rows along roads, roads.
pub fn every_thing(doc: &Document) -> Vec<Sel> {
    let mut v = Vec::new();
    for (k, t) in &doc.tiles {
        v.extend(t.tile.objects.iter().chain(&t.tile.attach_objects).map(|o| Sel::Object(*k, o.id)));
        v.extend(t.tile.spline_attachments.iter().map(|a| Sel::Attached(*k, a.id)));
        v.extend(t.tile.splines.iter().filter(|s| !s.deleted).map(|s| Sel::Spline(*k, s.id)));
    }
    v
}

impl Editor {
    /// A click or a box passes it by: it is hidden, locked or outside the cordon.
    pub fn passes_by(&self, s: Sel) -> bool {
        self.view_marks.skips(s) || !self.cordon_keeps(s)
    }

    /// `s` is inside the cordon (everything is while there is none): an object by where it
    /// stands, a road by either of its ends.
    pub fn cordon_keeps(&self, s: Sel) -> bool {
        let c = &self.hammer.cordon;
        if !c.active() {
            return true;
        }
        let Some(doc) = self.doc.as_ref() else { return true };
        match s {
            Sel::Spline(k, id) => match doc.spline(k, id) {
                Some(sp) => {
                    let org = tile_origin(k);
                    let a = org + DVec2::new(sp.pos[0], sp.pos[1]);
                    c.keeps(a) || c.keeps(omsi_geometry::SplineCurve::from_map(sp, org).end_point().truncate())
                }
                None => true,
            },
            s => selection::origin_of(doc, s).is_none_or(|o| c.keeps(o.pos)),
        }
    }

    /// Everything not selected hidden (Hammer's Shift+H): the selection is left alone in the
    /// view. How many were hidden.
    pub fn hide_unselected(&mut self) -> usize {
        let Some(doc) = self.doc.as_ref() else { return 0 };
        let keep: HashSet<Sel> = self.selection().into_iter().collect();
        if keep.is_empty() {
            return 0;
        }
        let before = self.view_marks.hidden.len();
        let v: Vec<Sel> = every_thing(doc).into_iter().filter(|s| !keep.contains(s)).collect();
        self.view_marks.hidden.extend(v);
        self.view_marks.hidden.len() - before
    }

    /// `sels` shown again if all of them are hidden, else all of them hidden (the eye of a
    /// row in the Objects list). What is hidden is let go from the selection. True: shown.
    pub fn toggle_hidden(&mut self, sels: &[Sel]) -> bool {
        if !sels.is_empty() && sels.iter().all(|s| self.view_marks.hidden.contains(s)) {
            for s in sels {
                self.view_marks.hidden.remove(s);
            }
            return true;
        }
        self.view_marks.hidden.extend(sels.iter().copied());
        let left: Vec<Sel> = self.selection().into_iter().filter(|s| !self.view_marks.hidden.contains(s)).collect();
        if left.len() != self.selection().len() {
            self.set_selection(left);
        }
        false
    }

    // ------------------------------------------------------------ paste special

    /// Paste special: `spec.copies` copies of the selection, each on from the one before by
    /// the offset (or along the road), turned and grown a step more. One undo step; the
    /// originals and every copy are selected. How many things were made.
    pub fn array_copies(&mut self, lib: &Library, spec: &ArraySpec) -> usize {
        let sels = self.selection();
        let Some(doc) = self.doc.as_ref() else { return 0 };
        let (copied, places) = array_plan(doc, &sels, spec);
        if copied.is_empty() {
            return 0;
        }
        if places.is_empty() {
            self.toast(if spec.along_road.is_some() { tr("No road within 60 m to put the copies along", "В пределах 60 м нет дороги, вдоль которой ставить копии") } else { tr("No copies to make", "Копий не задано") });
            return 0;
        }
        let Some(doc) = self.doc.as_mut() else { return 0 };
        let clip = crate::clipboard::copy(doc, &copied, |f| lib.find(f).map(|a| a.abs_height).unwrap_or(false));
        if clip.is_empty() {
            return 0;
        }
        self.history.begin(tr("Paste special", "Особая вставка"));
        self.history.touch_global(doc);
        let mut all = sels.clone();
        let mut made = 0;
        let mut lost = 0;
        let mut scales = Vec::new();
        for p in &places {
            for k in crate::clipboard::tiles_touched(doc, &clip, p.centre) {
                self.history.touch_tile(doc, k);
            }
            let at = DVec3::new(p.centre.x, p.centre.y, doc.ground(p.centre));
            let mut got = crate::clipboard::paste(doc, &clip, at);
            lost += clip.len() - got.len();
            if p.turn.abs() > 1e-9 {
                let from: Vec<selection::Origin> = got.iter().filter_map(|s| selection::origin_of(doc, *s)).collect();
                got = selection::transform(doc, &mut self.history, &from, p.centre, p.turn, DVec2::ZERO);
            }
            if p.lift.abs() > 1e-9 {
                for s in &got {
                    match *s {
                        Sel::Object(k, id) => {
                            if let Some(o) = selection::any_object_mut(doc, k, id) {
                                o.pos[2] += p.lift;
                            }
                        }
                        Sel::Spline(k, id) => {
                            if let Some(sp) = doc.tiles.get_mut(&k).and_then(|t| t.tile.splines.iter_mut().find(|x| x.id == id)) {
                                sp.pos[2] += p.lift;
                            }
                        }
                        Sel::Attached(..) => {}
                    }
                    let (Sel::Object(k, _) | Sel::Spline(k, _) | Sel::Attached(k, _)) = *s;
                    if let Some(t) = doc.tiles.get_mut(&k) {
                        t.touch_content();
                    }
                }
            }
            if (p.scale - 1.0).abs() > 1e-4 {
                scales.extend(got.iter().filter(|s| matches!(s, Sel::Object(..))).map(|s| (*s, DVec3::splat(p.scale))));
            }
            made += got.len();
            all.extend(got);
        }
        if scales.is_empty() {
            self.history.commit();
        } else {
            // (the step stays open: `apply_scales` makes the scaled types and closes it)
            self.scale_requests.extend(scales);
        }
        if lost > 0 {
            self.toast(format!("{} {lost}", tr("Left out (off the map):", "Пропущено (за картой):")));
        }
        self.set_selection(all);
        made
    }

    // ------------------------------------------------------------ randomize

    /// Each selected object turned, tilted, moved and grown by its own random amount within
    /// `spec`. One undo step. How many objects.
    pub fn randomize(&mut self, spec: &RandomSpec) -> usize {
        let sels = self.selection();
        let Some(doc) = self.doc.as_mut() else { return 0 };
        let objs: Vec<(TileKey, i64)> = sels.iter().filter_map(|s| if let Sel::Object(k, id) = *s { Some((k, id)) } else { None }).collect();
        if objs.is_empty() {
            return 0;
        }
        self.history.begin(tr("Randomize", "Случайный разброс"));
        let mut now = Vec::new();
        let mut scales = Vec::new();
        for (k, id) in objs {
            self.history.touch_tile(doc, k);
            let Some(o) = selection::any_object_mut(doc, k, id) else { continue };
            o.rot[0] = roads::norm_deg(o.rot[0] + spec.yaw * spread(spec.seed, id, 1));
            if spec.tilt > 0.0 {
                o.rot[1] += spec.tilt * spread(spec.seed, id, 2);
                o.rot[2] += spec.tilt * spread(spec.seed, id, 3);
            }
            let to = tile_origin(k) + DVec2::new(o.pos[0], o.pos[1]) + DVec2::new(spread(spec.seed, id, 4), spread(spec.seed, id, 5)) * spec.jitter;
            if let Some(t) = doc.tiles.get_mut(&k) {
                t.touch_content();
            }
            let mut sel = Sel::Object(k, id);
            if spec.jitter > 0.0 {
                let nk = tile_of(to);
                if doc.tiles.contains_key(&nk) {
                    self.history.touch_tile(doc, nk);
                    sel = selection::place_object_at(doc, k, id, to).unwrap_or(sel);
                }
            }
            let (lo, hi) = (spec.scale.0.min(spec.scale.1), spec.scale.0.max(spec.scale.1));
            if (lo - 1.0).abs() > 1e-4 || (hi - 1.0).abs() > 1e-4 {
                let f = lo + (hi - lo) * (spread(spec.seed, id, 6) * 0.5 + 0.5);
                if (f - 1.0).abs() > 1e-4 {
                    scales.push((sel, DVec3::splat(f.max(0.05))));
                }
            }
            now.push(sel);
        }
        if let Some(doc) = self.doc.as_mut() {
            sync_entry_points(doc);
        }
        if scales.is_empty() {
            self.history.commit();
        } else {
            self.scale_requests.extend(scales);
        }
        let n = now.len();
        let rest: Vec<Sel> = sels.into_iter().filter(|s| !matches!(s, Sel::Object(..))).collect();
        now.extend(rest);
        self.set_selection(now);
        n
    }

    // ------------------------------------------------------------ replace

    /// The selected objects made objects of `rel` where they stand, turned and lifted as they
    /// were; one that was a scaled copy keeps its size. One undo step. How many.
    pub fn replace_with_asset(&mut self, rel: &str) -> usize {
        let sels = self.selection();
        let Some(doc) = self.doc.as_mut() else { return 0 };
        let mut n = 0;
        let mut scales = Vec::new();
        self.history.begin(tr("Replace objects", "Замена объектов"));
        for s in &sels {
            match *s {
                Sel::Attached(k, id) => {
                    self.history.touch_tile(doc, k);
                    if let Some(a) = doc.attachment_mut(k, id) {
                        a.file = rel.to_string();
                        n += 1;
                    }
                    if let Some(t) = doc.tiles.get_mut(&k) {
                        t.touch_content();
                    }
                }
                Sel::Object(k, id) => {
                    self.history.touch_tile(doc, k);
                    if let Some(o) = selection::any_object_mut(doc, k, id) {
                        let size = crate::scaled::base_of(&o.file).1;
                        o.file = rel.to_string();
                        n += 1;
                        if (size - DVec3::ONE).abs().max_element() > 1e-6 {
                            scales.push((*s, size));
                        }
                    }
                    if let Some(t) = doc.tiles.get_mut(&k) {
                        t.touch_content();
                    }
                }
                Sel::Spline(..) => {}
            }
        }
        if scales.is_empty() {
            self.history.commit();
        } else {
            self.scale_requests.extend(scales);
        }
        n
    }

    // ------------------------------------------------------------ cordon

    /// The cordon round the selection (and a few metres more). False: nothing is selected.
    pub fn cordon_to_selection(&mut self) -> bool {
        let Some(doc) = self.doc.as_ref() else { return false };
        let mut lo = DVec2::splat(f64::INFINITY);
        let mut hi = DVec2::splat(f64::NEG_INFINITY);
        for s in self.selection() {
            let pts: Vec<DVec2> = match s {
                Sel::Spline(k, id) => doc.spline(k, id).map(|sp| {
                    let c = omsi_geometry::SplineCurve::from_map(sp, tile_origin(k));
                    (0..=8).map(|i| c.point_at(sp.length * i as f64 / 8.0).truncate()).collect()
                }),
                s => selection::origin_of(doc, s).map(|o| vec![o.pos]),
            }
            .unwrap_or_default();
            for p in pts {
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        if !lo.is_finite() {
            return false;
        }
        self.hammer.cordon.set(lo - DVec2::splat(10.0), hi + DVec2::splat(10.0));
        true
    }

    /// A new cordon box to be drawn: two clicks (or a drag) on the map.
    pub fn draw_cordon(&mut self) {
        self.hammer.cordon.drawing = Some(None);
        self.toast(tr("Cordon: click one corner on the map, then the other (or drag); Esc calls it off", "Кордон: кликните один угол на карте, затем другой (или протяните); Esc отменяет"));
    }

    /// The cordon box is being drawn: the clicks are its.
    pub fn cordon_drawing(&self) -> bool {
        self.hammer.cordon.drawing.is_some()
    }

    /// A press on the map while a cordon is being drawn: its first corner, or its second.
    /// True: the press was the cordon's.
    pub(super) fn cordon_press(&mut self) -> bool {
        let Some(first) = self.hammer.cordon.drawing else { return false };
        let Some(c) = self.cursor else { return true };
        match first {
            None => self.hammer.cordon.drawing = Some(Some(c.truncate())),
            Some(a) => self.finish_cordon(a, c.truncate()),
        }
        true
    }

    /// The button let go while a cordon is being drawn: a drag puts its second corner there.
    pub(super) fn cordon_release(&mut self, dragged: bool) -> bool {
        let Some(first) = self.hammer.cordon.drawing else { return false };
        if let (true, Some(a), Some(c)) = (dragged, first, self.cursor) {
            self.finish_cordon(a, c.truncate());
        }
        true
    }

    fn finish_cordon(&mut self, a: DVec2, b: DVec2) {
        self.hammer.cordon.drawing = None;
        self.hammer.cordon.set(a, b);
        if !self.hammer.cordon.on {
            self.toast(tr("The cordon box is too small", "Рамка кордона слишком мала"));
        }
    }

    /// What the view leaves out (hidden roads, what lies outside the cordon), the cordon's box,
    /// and Paste special's ghosts.
    pub(super) fn hammer_extras(&self, x: &mut FrameExtras, cam: &crate::camera::Camera, w: f32) {
        let Some(doc) = self.doc.as_ref() else { return };
        x.hidden_splines.extend(self.view_marks.hidden.iter().copied().filter(|s| matches!(s, Sel::Spline(..))));
        let c = self.hammer.cordon;
        if c.active() {
            // (the tiles all outside are not drawn at all; those across the edge lose what is
            // outside one by one)
            let mut edge: Vec<TileKey> = doc.tiles.keys().copied().filter(|k| c.keeps_tile(*k) && !c.whole_tile(*k)).collect();
            edge.sort_unstable();
            for k in edge {
                let t = &doc.tiles[&k].tile;
                let org = tile_origin(k);
                for o in t.objects.iter().chain(&t.attach_objects) {
                    let s = Sel::Object(k, o.id);
                    if !c.keeps(org + DVec2::new(o.pos[0], o.pos[1])) && !self.view_marks.hidden.contains(&s) {
                        x.resized.push((s, DVec3::ZERO));
                    }
                }
                for sp in t.splines.iter().filter(|s| !s.deleted) {
                    let s = Sel::Spline(k, sp.id);
                    if !self.cordon_keeps(s) {
                        x.hidden_splines.insert(s);
                    }
                }
            }
        }
        // the box: drawn while in force and while being drawn
        let corners = match c.drawing {
            Some(Some(a)) => self.cursor.map(|p| (a.min(p.truncate()), a.max(p.truncate()))),
            Some(None) => None,
            None if c.active() => Some((c.min, c.max)),
            None => None,
        };
        if let Some((lo, hi)) = corners {
            let col = if c.drawing.is_some() { [1.0, 0.85, 0.2, 1.0] } else { [1.0, 0.55, 0.15, 0.9] };
            let pts = [lo, DVec2::new(hi.x, lo.y), hi, DVec2::new(lo.x, hi.y)];
            for i in 0..4 {
                let (a, b) = (pts[i], pts[(i + 1) % 4]);
                // (in pieces, so the line lies on the ground)
                let n = ((b - a).length() / 25.0).ceil().clamp(1.0, 200.0) as usize;
                for j in 0..n {
                    let p = a + (b - a) * (j as f64 / n as f64);
                    let q = a + (b - a) * ((j + 1) as f64 / n as f64);
                    line(&mut x.overlay, cam, DVec3::new(p.x, p.y, doc.ground(p) + 0.6), DVec3::new(q.x, q.y, doc.ground(q) + 0.6), w * 1.5, col);
                }
            }
        }
        // Paste special: where each copy goes
        if let Some(spec) = self.hammer.array_preview.as_ref() {
            let sels = self.selection();
            let (copied, places) = array_plan(doc, &sels, spec);
            let Some(mid) = selection::centre(doc, &copied) else { return };
            let objs: Vec<(String, DVec2, f64, [f64; 3])> = copied
                .iter()
                .filter_map(|s| match *s {
                    Sel::Object(k, id) => selection::any_object(doc, k, id).map(|o| (o.file.clone(), tile_origin(k) + DVec2::new(o.pos[0], o.pos[1]) - mid, o.pos[2], o.rot)),
                    _ => None,
                })
                .collect();
            let mut ghosts = 0;
            for p in &places {
                let g = doc.ground(p.centre);
                disc(&mut x.overlay, cam, DVec3::new(p.centre.x, p.centre.y, g + 0.3), w * 2.5, [0.35, 0.85, 0.45, 0.9]);
                for (rel, off, z, rot) in &objs {
                    if ghosts >= 1500 {
                        break;
                    }
                    let at = selection::turn_point(p.centre + *off, p.centre, p.turn);
                    x.ghosts.push(Ghost { rel: rel.clone(), world: DVec3::new(at.x, at.y, doc.ground(at) + z + p.lift), rot: [rot[0] + p.turn, rot[1], rot[2]], tint: [0.35, 0.85, 0.45, 0.35] });
                    ghosts += 1;
                }
            }
        }
    }

    // ------------------------------------------------------------ selection sets

    /// The selection kept as a set under the next free name. Its place in the list (None:
    /// nothing is selected).
    pub fn save_selection_set(&mut self) -> Option<usize> {
        let v = self.selection();
        if v.is_empty() {
            return None;
        }
        let mut i = self.hammer.sets.len() + 1;
        let name = loop {
            let n = format!("{} {i}", tr("Set", "Набор"));
            if !self.hammer.sets.iter().any(|(m, _)| *m == n) {
                break n;
            }
            i += 1;
        };
        self.hammer.sets.push((name, v));
        Some(self.hammer.sets.len() - 1)
    }

    /// Set `i` selected again (added to the selection with `add`); what has gone from the map
    /// since is left out. How many.
    pub fn recall_selection_set(&mut self, i: usize, add: bool) -> usize {
        let Some((_, v)) = self.hammer.sets.get(i) else { return 0 };
        let doc = self.doc.as_ref();
        let alive: Vec<Sel> = v
            .iter()
            .copied()
            .filter(|s| {
                doc.is_some_and(|d| match *s {
                    Sel::Object(k, id) => selection::any_object(d, k, id).is_some(),
                    Sel::Spline(k, id) => d.spline(k, id).is_some(),
                    Sel::Attached(k, id) => d.attachment(k, id).is_some(),
                })
            })
            .collect();
        let mut sel = if add { self.selection() } else { Vec::new() };
        for s in &alive {
            if !sel.contains(s) {
                sel.push(*s);
            }
        }
        let n = alive.len();
        self.set_selection(sel);
        n
    }
}

#[cfg(test)]
#[path = "hammer_tests.rs"]
mod tests;
