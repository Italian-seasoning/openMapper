//! A pedestrian crossing put into a road between junctions, in one click: the road is cut
//! where it is clicked (as the knife cuts it), a few metres of it are taken out, and the gap is
//! filled by a plate of its own of the same road - a junction of two arms, see
//! [`crate::junction::Options::mid_crossing`] - with zebra bars across its middle, its kerbs
//! lowered there and a footpath across the carriageway joined to the footways on both sides.
//!
//! The plate is a scenery object, not a spline: openOMSI makes its cars give way to people
//! only where a footpath crosses a roadway's path *of the same object* (a person on it stops
//! the cars coming), so the lanes through the crossing and the footpath across them must be
//! one object's. The plate's spline helpers are where the road's two ends meet it, and its
//! lanes start and end where the road's lanes do, so the game links them as it links any
//! junction's. Optionally it gets lights that turn red for the cars only when somebody asks
//! ([`crate::signal_plan::Template::OnRequest`]), with their heads.
//!
//! It is one of openMapper's junctions: it is made again, given lights or taken out (made
//! again with no crossing: the road is joined across) in its properties as any is.

use glam::{DVec2, DVec3};

use crate::assets::Assets;
use crate::doc::{tile_of, tile_origin, Sel, TileKey};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::roads;
use crate::signal_plan::{Layout, Template};

/// What the crossing tool lays.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Params {
    /// The tool is on: a click on a road puts a crossing in there.
    pub on: bool,
    /// With lights that turn red for the vehicles when somebody asks.
    pub lights: bool,
    /// Another of the Roads tool's tools was on the last frame (ticking one turns this off).
    pub others_were: bool,
}

/// How long the piece cut into the road is (m): the crossing in its middle, three metres
/// along, and room for the kerb to come down and back up either side.
pub const GAP: f64 = 6.0;

/// The options a crossing piece is made with: a crossing on the arm running out along `out`,
/// and the lights on request when wanted (their times as the assistant proposes them, the
/// crossing `width` m long).
pub fn piece_options(out: f64, other: f64, width: f64, lights: bool, left_hand: bool) -> crate::junction::Options {
    let layout = Layout { outs: vec![out, other], ways: None, walks: vec![(0, width)], left_hand };
    let plan = lights.then(|| crate::signal_plan::propose(&layout)).flatten().map(|mut c| {
        c.template = Template::OnRequest;
        c
    });
    crate::junction::Options { crossings: vec![out], mid_crossing: true, lights: plan.is_some(), plan, ..Default::default() }
}

/// How wide a road type's carriageway is (m), from its street lanes: the crossing's length.
fn carriageway(model: &crate::assets::SplineModel) -> f64 {
    let lanes: Vec<(f64, f64)> = model.def.paths.iter().filter(|p| p.kind == 0).map(|p| (p.start[0] as f64, p.width as f64)).collect();
    if lanes.is_empty() {
        return model.half_width as f64 * 2.0;
    }
    let lo = lanes.iter().map(|(x, w)| x - w / 2.0).fold(f64::MAX, f64::min);
    let hi = lanes.iter().map(|(x, w)| x + w / 2.0).fold(f64::MIN, f64::max);
    hi - lo + 1.0
}

impl Editor {
    /// The crossing tool's click: a crossing put into the road under the cursor.
    pub fn insert_crossing_click(&mut self, assets: &mut Assets) {
        let Some(c) = self.cursor else { return };
        let Some((k, id, at)) = self.road_at(c.truncate()) else {
            self.error(tr("No road there to cut", "Здесь нет дороги, которую можно разрезать"));
            return;
        };
        self.insert_crossing_at(assets, k, id, at);
    }

    /// A crossing put into spline `id` at `at` m along it, all of it one undo step: the road
    /// cut and [`GAP`] m of it taken out, the piece laid in the gap. The piece's IDCode.
    pub fn insert_crossing_at(&mut self, assets: &mut Assets, k: TileKey, id: i64, at: f64) -> Option<i64> {
        let Some(doc) = self.doc.as_ref() else { return None };
        let file = doc.spline(k, id)?.file.clone();
        let (Some(content), asphalt) = (self.content_dir.clone(), self.asphalt.clone()) else {
            self.error(tr("The crossing's plate needs a content folder to be written into", "Для площадки перехода нужна папка контента"));
            return None;
        };
        let Some(model) = assets.spline_wait(&file, 3000).filter(|m| m.joinable() && !m.is_track()) else {
            self.error(tr("A crossing goes into a road, not a track or a path", "Переход ставится на дорогу, а не на путь или тропу"));
            return None;
        };
        let left_hand = doc.global.left_hand_traffic;
        let lights = self.insert_crossing.lights;
        let near = doc.spline(k, id).map(|s| omsi_geometry::SplineCurve::from_map(s, tile_origin(k)).point_at(at).truncate())?;
        let doc = self.doc.as_mut()?;
        self.history.begin(tr("Insert crossing", "Вставить переход"));
        // (every tile round it: the pieces of road, the plate and its signal poles)
        let (lo, hi) = (tile_of(near - DVec2::splat(GAP + 40.0)), tile_of(near + DVec2::splat(GAP + 40.0)));
        for x in lo.0..=hi.0 {
            for y in lo.1..=hi.1 {
                if doc.tiles.contains_key(&(x, y)) {
                    self.history.touch_tile(doc, (x, y));
                }
            }
        }
        self.history.touch_global(doc);
        let made = (|| {
            let (Some(a), Some(b)) = doc.cut_at(k, id, at) else { return None };
            let a = doc.trim(a.0, a.1, a.2, GAP / 2.0)?;
            let b = doc.trim(b.0, b.1, b.2, GAP / 2.0)?;
            let arms = [crate::junction::Arm { key: a.0, id: a.1, at_end: a.2 }, crate::junction::Arm { key: b.0, id: b.1, at_end: b.2 }];
            // the ends either side of the gap, and the way each runs out of it
            let end = |arm: &crate::junction::Arm| -> Option<(DVec3, f64)> {
                let s = doc.spline(arm.key, arm.id)?;
                let c = omsi_geometry::SplineCurve::from_map(s, tile_origin(arm.key));
                let l = if arm.at_end { s.length } else { 0.0 };
                Some((c.point_at(l), roads::norm_deg(if arm.at_end { c.heading_at(l) + 180.0 } else { c.heading_at(l) })))
            };
            let ((pa, out_a), (pb, out_b)) = (end(&arms[0])?, end(&arms[1])?);
            if (pa - pb).truncate().length() > GAP * 1.5 {
                return None;
            }
            let opts = piece_options(out_a, out_b, carriageway(&model), lights, left_hand);
            crate::junction::make_with(doc, assets, &content, asphalt.as_deref(), (pa + pb) * 0.5, &arms, &opts).map_err(|e| log::warn!("crossing: {e}")).ok()
        })();
        let Some(doc) = self.doc.as_mut() else { return None };
        match made {
            Some(piece) => {
                self.history.commit();
                let pk = doc.tiles.iter().find(|(_, t)| t.tile.objects.iter().any(|o| o.id == piece)).map(|(k, _)| *k).unwrap_or(k);
                self.set_selection(vec![Sel::Object(pk, piece)]);
                self.toast(tr("Crossing put in: cars give way to people on it", "Переход вставлен: машины уступают людям на нём"));
                Some(piece)
            }
            None => {
                self.history.rollback(doc);
                self.error(tr("There is no room for a crossing here: too near the road's end or a junction", "Здесь нет места для перехода: слишком близко к концу дороги или перекрёстку"));
                None
            }
        }
    }
}

#[cfg(test)]
mod tests;
