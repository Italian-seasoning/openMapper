//! `OPENMAPPER_TERRAIN` (with a map, at the 40th frame): the Terrain tool's newer modes run on
//! the map from the map's middle, for checks with no one at the screen.
//!
//! - `stamp,<dx>,<dy>[,<shape>]`: a stamp (hill, plateau, crater) pressed there; the cursor is
//!   left 70 m east of it, so the next stamp's preview shows.
//! - `ground,<dx>,<dy>`: the object nearest there turned into ground (painted with the last
//!   ground layer, kept), the Objects to ground mode shown.
//! - `slope,<dx>,<dy>`: the slope limit brush held there for two seconds.

use glam::{DVec2, DVec3};

use super::App;
use crate::doc::Sel;
use crate::editor::{TerrainMode, Tool};
use crate::terrain_shape::StampShape;

impl App {
    pub(super) fn terrain_hook(&mut self) {
        if self.frames != 40 {
            return;
        }
        let Ok(h) = std::env::var("OPENMAPPER_TERRAIN") else { return };
        let mut it = h.split(',');
        let what = it.next().unwrap_or_default().to_string();
        let v: Vec<f64> = it.clone().filter_map(|x| x.trim().parse().ok()).collect();
        let Some(doc) = self.ed.doc.as_ref() else { return };
        let n = doc.tiles.len().max(1) as f64;
        let centre = doc.tiles.keys().fold(DVec2::ZERO, |a, k| a + crate::doc::tile_origin(*k) + DVec2::splat(crate::doc::tile_size() * 0.5)) / n;
        let p = centre + DVec2::new(v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0));
        let at = |doc: &crate::doc::Document, q: DVec2| DVec3::new(q.x, q.y, doc.ground(q));
        self.ed.set_tool(Tool::Terrain);
        // (where the camera looks, and from how far)
        let (mut look, mut far) = (p, 170.0);
        let Some(assets) = self.assets.as_mut() else { return };
        match what.as_str() {
            "stamp" => {
                self.ed.terrain_mode = TerrainMode::Stamp;
                self.ed.brush_radius = 30.0;
                self.ed.terrain_x.stamp = match it.nth(2).map(str::trim) {
                    Some("plateau") => StampShape::Plateau,
                    Some("crater") => StampShape::Crater,
                    _ => StampShape::Hill,
                };
                self.ed.stamp(assets, p);
                let doc = self.ed.doc.as_ref().unwrap();
                let c = at(doc, p + DVec2::new(70.0, 0.0));
                self.ed.hover_point(assets, &self.lib, c);
                log::info!("terrain check: stamp at {p:?}, ground there now {:.2} m", self.ed.doc.as_ref().unwrap().ground(p));
            }
            "ground" => {
                self.ed.terrain_mode = TerrainMode::FromObjects;
                let doc = self.ed.doc.as_ref().unwrap();
                let best = doc.tiles.iter().flat_map(|(k, t)| t.tile.objects.iter().map(move |o| (Sel::Object(*k, o.id), (crate::doc::tile_origin(*k) + DVec2::new(o.pos[0], o.pos[1]) - p).length(), o.file.clone()))).min_by(|a, b| a.1.total_cmp(&b.1));
                let Some((sel, _, file)) = best else { return };
                if let Sel::Object(k, id) = sel {
                    if let Some(o) = doc.object(k, id) {
                        look = crate::doc::tile_origin(k) + DVec2::new(o.pos[0], o.pos[1]);
                        far = 60.0;
                    }
                }
                let layers = doc.global.ground_textures.len();
                self.ed.set_selection(vec![sel]);
                self.ed.terrain_x.to_ground.layer = layers.saturating_sub(1);
                self.ed.terrain_x.to_ground.remove = std::env::var_os("OPENMAPPER_TERRAIN_REMOVE").is_some();
                match self.ed.objects_to_ground(assets) {
                    Ok((n, moved)) => log::info!("terrain check: {file} turned into ground ({n} objects, {moved} samples, layer {} of {layers})", self.ed.terrain_x.to_ground.layer),
                    Err(e) => log::warn!("terrain check: {file}: {e}"),
                }
            }
            "slope" => {
                self.ed.terrain_mode = TerrainMode::SlopeLimit;
                self.ed.brush_radius = 40.0;
                let c = at(self.ed.doc.as_ref().unwrap(), p);
                self.ed.hover_point(assets, &self.lib, c);
                self.ed.left_press(assets, &self.lib, false);
                for _ in 0..40 {
                    self.ed.tick(assets, 0.05, true);
                }
                self.ed.tick(assets, 0.0, false);
                log::info!("terrain check: slope limit brushed at {p:?}; undo: {:?}", self.ed.history.undo_label());
            }
            _ => {}
        }
        // (the camera over the place, a little from the south-west)
        let h = self.ed.doc.as_ref().map(|d| d.ground(look)).unwrap_or(0.0);
        self.cam.jump_to(DVec3::new(look.x + far * 0.15, look.y, h), far);
        self.cam.yaw = 20.0;
        self.cam.pitch = 32.0;
        self.cam.snap();
    }
}
