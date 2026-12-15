//! What was made from a road type's shape and does not follow it when the type is changed:
//! openMapper's junction plates (their asphalt, kerbs and paths were made for its old widths)
//! and the road types of bus bays cut into it.

use super::*;

/// How far from a junction plate's middle the end of a road coming into it lies at most (m).
const REACH: f64 = 30.0;

impl Editor {
    /// openMapper's junction plates a road of type `rel` comes into: a free end of it within
    /// 30 m of the plate's middle, facing it.
    pub fn junctions_of_type(&self, rel: &str) -> Vec<i64> {
        let Some(doc) = self.doc.as_ref() else { return Vec::new() };
        // the free ends of the type's roads: where, and the heading out of the road there
        let mut ends: Vec<(DVec2, f64)> = Vec::new();
        for (k, t) in &doc.tiles {
            let org = tile_origin(*k);
            for s in t.tile.splines.iter().filter(|s| !s.deleted && s.file.eq_ignore_ascii_case(rel) && (s.prev_id == 0 || s.next_id == 0)) {
                let c = omsi_geometry::SplineCurve::from_map(s, org);
                if s.next_id == 0 {
                    ends.push((c.end_point().truncate(), c.heading_at(s.length)));
                }
                if s.prev_id == 0 {
                    ends.push((c.point_at(0.0).truncate(), c.heading_at(0.0) + 180.0));
                }
            }
        }
        if ends.is_empty() {
            return Vec::new();
        }
        let mut ids = Vec::new();
        for (k, t) in &doc.tiles {
            for o in t.tile.objects.iter().filter(|o| is_own_junction(&o.file)) {
                let centre = tile_origin(*k) + DVec2::new(o.pos[0], o.pos[1]);
                let comes = ends.iter().any(|(p, h)| {
                    let to = centre - *p;
                    let d = to.length();
                    let off = ((roads::heading_of(to) - h + 540.0).rem_euclid(360.0) - 180.0).abs();
                    d < REACH && (d < 1.0 || off < 35.0)
                });
                if comes {
                    ids.push(o.id);
                }
            }
        }
        ids
    }

    /// The junction plates of road type `rel` made again at the next tick for the roads they
    /// have now (the type's new widths, lanes and kerbs), in one undo step. How many.
    pub fn remake_junctions_of_type(&mut self, rel: &str) -> usize {
        let ids = self.junctions_of_type(rel);
        if !ids.is_empty() {
            self.history.begin(tr("Make the junctions of a road type again", "Перестроить перекрёстки типа дороги"));
            self.pending_rebuild.extend(ids.iter().copied());
        }
        ids.len()
    }

    /// The road types of bus bays on road type `rel` made from it as it is now, the next time a
    /// bay is cut into it (those made before were made from its old shape and kept).
    pub fn forget_bay_types(&mut self, rel: &str) {
        let key = format!("{}|", rel.to_lowercase());
        self.bay_types.retain(|k, _| !k.starts_with(&key));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_junctions_a_road_type_comes_into_are_found_and_made_again_in_one_step() {
        let mut doc = crate::selection::tests::flat_map(1);
        let t = doc.tiles.get_mut(&(0, 0)).unwrap();
        // two roads of the type end 6 m short of a plate at (100, 100), one of another type ends
        // at a second plate; a third plate has nothing of the type
        t.tile.splines.push(MapSpline { file: "Splines\\openMapper\\Avenue.sli".into(), id: 1, pos: [100.0, 44.0, 0.0], length: 50.0, ..Default::default() });
        t.tile.splines.push(MapSpline { file: "splines\\openmapper\\avenue.sli".into(), id: 2, pos: [100.0, 106.0, 0.0], length: 50.0, ..Default::default() });
        t.tile.splines.push(MapSpline { file: "Splines\\other.sli".into(), id: 3, pos: [300.0, 44.0, 0.0], length: 50.0, ..Default::default() });
        for (id, x) in [(10, 100.0), (11, 300.0), (12, 500.0)] {
            t.tile.objects.push(MapObject { file: format!("Sceneryobjects\\openMapper\\map\\junction_{id}.sco"), id, pos: [x, 100.0, 0.0], ..Default::default() });
        }
        let mut ed = Editor::default();
        ed.open(doc);
        assert_eq!(ed.junctions_of_type("Splines\\openMapper\\Avenue.sli"), vec![10]);
        assert_eq!(ed.remake_junctions_of_type("Splines\\openMapper\\Avenue.sli"), 1);
        assert_eq!(ed.pending_rebuild, vec![10]);
        assert!(ed.junctions_of_type("Splines\\Nothing.sli").is_empty());
        // the bays' road types made from it are made anew
        ed.bay_types.insert("splines\\openmapper\\avenue.sli|1|3.00".into(), Err("x".into()));
        ed.bay_types.insert("splines\\other.sli|1|3.00".into(), Err("x".into()));
        ed.forget_bay_types("Splines\\openMapper\\Avenue.sli");
        assert_eq!(ed.bay_types.len(), 1);
    }
}
