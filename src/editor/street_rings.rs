//! The street model's roundabouts laid as rings: the ring of its own one-way road type round the
//! fitted circle, the roads that ran onto it brought in along its radius and joined to it as
//! the Roads tool's roundabout does ([`Editor::ring_entries`], then the junctions where they
//! cross the ring). OSM draws a ring as many short pieces; laid as streets they would be made
//! one plate of asphalt.

use super::*;

impl Editor {
    /// Lay one ring of type `rel` (`half` metres each side of its line), with the road ends
    /// `arms` that ran onto it. Inside the open history step of the streets. How many roads
    /// were joined to it.
    pub(super) fn lay_ring(&mut self, assets: &mut Assets, ring: &crate::street_model::Ring, rel: &str, half: f64, arms: &[(TileKey, i64, bool)]) -> Result<usize, String> {
        let doc = self.doc.as_ref().ok_or("no map")?;
        // (and the roads that end just outside it facing it without having run onto it in the
        // data: they come in too, and need their room as much)
        let r0 = ring.radius.max(crate::roundabout::MIN_RADIUS);
        let content = self.content_dir.clone();
        let arms = super::ring::ends_facing(doc, assets, content.as_deref(), ring.centre, r0 - 0.5, r0 + 12.0, &[], arms);
        let arms = &arms[..];
        // (each road's junction on the ring takes some of it either side, and a piece of ring
        // is left between every two: a small ring with many roads is laid a little wider, and
        // their corners a little tighter, until they fit; else its junctions run into one another
        // and eat the ring)
        let files: Vec<String> = arms.iter().filter_map(|e| doc.spline(e.0, e.1).map(|s| s.file.clone())).collect();
        let halves: Vec<f64> = files.iter().map(|f| assets.spline(f).map(|m| m.half_width as f64).unwrap_or(4.0)).collect();
        // (never wider than to the end of a road too short to be cut back to come in: a stub
        // between the ring and a junction just outside it)
        let cap = arms
            .iter()
            .filter(|e| super::helpers::chain_far_end(doc, **e).map(|x| x.0).unwrap_or(f64::MAX) < 35.0)
            .filter_map(|e| crate::roundabout::back_along(doc, *e, 0.0).map(|(p, _)| (p.truncate() - ring.centre).length() - 1.0))
            .fold(f64::MAX, f64::min);
        let (r, corner) = ring_fit(r0, half, &halves, cap);
        let c = ring.centre;
        let saved = (self.road_type.clone(), self.road_styles.clone());
        self.road_type = Some(rel.to_string());
        for f in files.iter().map(String::as_str).chain([rel]) {
            let st = crate::road_maker::JunctionStyle { corner, ..self.road_styles.get(f) };
            self.road_styles.set(f, st);
        }
        log::debug!("ring at ({:.0}, {:.0}): radius {:.1} laid at {r:.1}, corners {corner:.2}, {} roads", c.x, c.y, ring.radius, arms.len());
        let done = self.lay_ring_at(assets, c, r, rel, half, arms);
        (self.road_type, self.road_styles) = saved;
        done
    }

    fn lay_ring_at(&mut self, assets: &mut Assets, c: DVec2, r: f64, rel: &str, half: f64, arms: &[(TileKey, i64, bool)]) -> Result<usize, String> {
        let doc = self.doc.as_ref().ok_or("no map")?;
        // (all of it on the map: a ring cut at the map's edge is no ring)
        if (0..32).any(|k| !doc.tiles.contains_key(&tile_of(c + DVec2::from_angle(k as f64 / 32.0 * std::f64::consts::TAU) * (r + half)))) {
            return Err("the ring runs off the map".into());
        }
        // (level, at the heights the roads come in at)
        let at: Vec<f64> = arms.iter().filter_map(|e| crate::roundabout::back_along(doc, *e, 0.0).map(|(p, _)| p.z)).collect();
        let z = crate::roundabout::ring_height(&at, doc.ground(c));
        let clockwise = self.ring_clockwise(assets, rel);
        let segs = crate::roundabout::ring(c, r, clockwise);
        let start = Anchor { pos: DVec3::new(segs[0].start.x, segs[0].start.y, z), heading: segs[0].heading, ..Default::default() };
        let made = self.lay_road(assets, rel, &segs, z, z, start, None, half).ok_or("the ring could not be laid")?;
        let doc = self.doc.as_mut().ok_or("no map")?;
        // the ring closes on itself
        let (first, last) = (made[0], *made.last().unwrap());
        if let Some(s) = doc.tiles.get_mut(&first.0).and_then(|t| t.tile.splines.iter_mut().find(|s| s.id == first.1)) {
            s.prev_id = last.1;
        }
        if let Some(s) = doc.tiles.get_mut(&last.0).and_then(|t| t.tile.splines.iter_mut().find(|s| s.id == last.1)) {
            s.next_id = first.1;
        }
        for k in made.iter().map(|m| m.0).collect::<Vec<_>>() {
            doc.tiles.get_mut(&k).map(|t| t.touch_content());
        }
        // the roads brought in square to the ring, at its height, and joined to it where they
        // cross its line
        let n = self.ring_entries(assets, c, r, z, half, &made, arms, true);
        self.no_fold = true;
        let joined = self.make_junctions(assets, &made, half, None, None);
        self.no_fold = false;
        if n < arms.len() {
            log::debug!("ring at ({:.0}, {:.0}): {} of {} roads brought in", c.x, c.y, n, arms.len());
        }
        Ok(joined)
    }
}

/// The radius a ring of half width `ring_half` is laid at, and how tight its junctions' corners
/// are (the road style's `corner`), for roads of half widths `arms` to come into it with a
/// piece of ring left between every two: as it is where they fit; else wider, by at most a
/// third or 4 m; else, at that, the corners tighter (no tighter than 0.55).
pub fn ring_fit(r: f64, ring_half: f64, arms: &[f64], cap: f64) -> (f64, f64) {
    // (each road's junction takes as much of the ring either side as the straight it comes in
    // along, its corner radius and 3 m, and a metre more: as `ring_entries` spreads them)
    let room = |k: f64| arms.iter().map(|h| 2.0 * (crate::junction::radius(&[*h, ring_half]) * k + 4.0)).sum::<f64>();
    let round = |r: f64| std::f64::consts::TAU * r;
    if arms.is_empty() || room(1.0) <= round(r) {
        return (r, 1.0);
    }
    let wide = (r * 1.35).max(r + 4.0).min(crate::street_model::RING_MAX).min(cap).max(r);
    let need = room(1.0) / std::f64::consts::TAU;
    if need <= wide {
        return (need, 1.0);
    }
    let fixed = arms.len() as f64 * 8.0;
    let k = ((round(wide) - fixed) / (room(1.0) - fixed)).clamp(0.55, 1.0);
    (wide, k)
}

#[cfg(test)]
mod tests {
    use super::ring_fit;

    #[test]
    fn a_small_ring_with_many_roads_is_widened_then_tightened() {
        // (two roads fit a ring of 20 m as it is)
        assert_eq!(ring_fit(20.0, 4.0, &[6.0, 6.0], f64::MAX), (20.0, 1.0));
        // (five roads on a ring of 12 m: wider by 4 m at most, the corners tighter)
        let (r, k) = ring_fit(12.0, 4.0, &[6.0; 5], f64::MAX);
        assert!((r - 16.2).abs() < 1e-9 && k < 1.0 && k >= 0.55, "{r} {k}");
        // (three on 14 m: only wider)
        let (r, k) = ring_fit(14.0, 4.0, &[6.0; 3], f64::MAX);
        assert!(r > 14.0 && r <= 18.9 && k == 1.0, "{r} {k}");
        // (five on 12 m with a stub ending 13 m out: no wider than that, the corners tighter)
        let (r, k) = ring_fit(12.0, 4.0, &[6.0; 5], 12.0);
        assert!(r == 12.0 && k < 0.6, "{r} {k}");
    }
}
