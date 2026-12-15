//! `OPENMAPPER_MULTI` (with `OPENMAPPER_DEMO=SAMPLE:<name>`): the Multi-Spline tool driven as a
//! person does, for a check in the app. `<types>;<x,y>;<x,y>…`: the spline types (`|` between
//! them, from left to right; a `!` before one mirrors it, a `~` makes it run back), then the
//! clicks, metres from the map's middle; the last point is only hovered, so the next stretch
//! shows. `OPENMAPPER_MULTI_ALIGN=<row>,<row>[,<step>]` then selects a spline of each of those
//! rows of the set (the first the reference) and shows "Make parallel" at that step.
//! `OPENMAPPER_MULTI_VIEW=<distance>,<pitch>,<yaw>[,<dx>,<dy>]` sets the view (its middle that far
//! from the last point).

use super::*;

impl App {
    pub(super) fn demo_multi(&mut self, spec: &str) {
        let parts: Vec<&str> = spec.split(';').collect();
        let Some(types) = parts.first() else { return };
        let Some(doc) = self.ed.doc.as_ref() else { return };
        let n = doc.tiles.len().max(1) as f64;
        let centre = doc.tiles.keys().fold(DVec2::ZERO, |a, k| a + tile_origin(*k) + DVec2::splat(tile_size() * 0.5)) / n;
        self.ed.set_tool(Tool::Roads);
        self.ed.multi.on = true;
        self.ed.keep_drawing = true;
        self.ed.multi.layout.rows = types
            .split('|')
            .map(|t| {
                let (mirror, reverse) = (t.contains('!'), t.contains('~'));
                let file = t.trim_start_matches(['!', '~']).to_string();
                let half = self.lib.find(&file).map(|a| a.half_width as f64).unwrap_or(1.0);
                crate::multispline::Row { file, half, gap: 0.0, mirror, reverse }
            })
            .collect();
        self.ed.multi.layout.name = "Check".into();
        let Some(assets) = self.assets.as_mut() else { return };
        for f in self.ed.multi.layout.rows.iter().map(|r| r.file.clone()).collect::<Vec<_>>() {
            let t0 = std::time::Instant::now();
            while assets.spline(&f).is_none() && !assets.spline_failed(&f) && t0.elapsed().as_secs() < 20 {
                assets.poll();
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        let points: Vec<DVec2> = parts[1..].iter().filter_map(|p| {
            let v: Vec<f64> = p.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            (v.len() == 2).then(|| centre + DVec2::new(v[0], v[1]))
        }).collect();
        let mut last = centre;
        for (i, p) in points.iter().enumerate() {
            let z = self.ed.doc.as_ref().map(|d| d.ground(*p)).unwrap_or(0.0);
            self.ed.hover_point(assets, &self.lib, DVec3::new(p.x, p.y, z));
            if i + 1 < points.len() {
                self.ed.left_press(assets, &self.lib, false);
            }
            last = *p;
        }
        for r in &self.ed.multi.layout.rows {
            log::info!("multi check: row {} half {:.2} gap {:.2} model {:?} failed {}", r.file, r.half, r.gap, assets.spline(&r.file).map(|m| m.half_width), assets.spline_failed(&r.file));
        }
        log::info!("multi check: offsets {:?}", self.ed.multi.layout.offsets());
        for t in &self.ed.toasts {
            log::info!("multi check: toast ({}) {}", t.error, t.text);
        }
        if let Some(plan) = &self.ed.multi.plan {
            log::info!("multi check: next stretch planned, problem {:?}", plan.problem);
        }
        // the set's splines, row by row from left to right of the first stretch
        let mut made: Vec<(crate::doc::TileKey, i64, f64)> = Vec::new();
        if let Some(doc) = self.ed.doc.as_ref() {
            let first = points.first().copied().unwrap_or(centre);
            for (k, t) in &doc.tiles {
                let org = tile_origin(*k);
                for s in t.tile.splines.iter().filter(|s| !s.deleted && self.ed.multi.layout.rows.iter().any(|r| r.file == s.file)) {
                    let c = omsi_geometry::SplineCurve::from_map(s, org);
                    log::info!("multi check: spline {} {} at ({:.2}, {:.2}) h {:.1} len {:.2} r {:.2} mirror {} prev {} next {}", s.id, s.file, c.start.x, c.start.y, s.heading, s.length, s.radius, s.mirror, s.prev_id, s.next_id);
                    for end in [c.point_at(0.0), c.end_point()] {
                        if (end.truncate() - first).length() < 30.0 {
                            made.push((*k, s.id, (end.truncate() - first).x));
                        }
                    }
                }
            }
        }
        made.sort_by(|a, b| a.2.total_cmp(&b.2));
        made.dedup_by_key(|m| m.1);
        if let Ok(a) = std::env::var("OPENMAPPER_MULTI_ALIGN") {
            let v: Vec<f64> = a.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            let pick = |i: Option<&f64>| i.and_then(|i| made.get(*i as usize)).map(|m| crate::doc::Sel::Spline(m.0, m.1));
            if let (Some(r), Some(o)) = (pick(v.first()), pick(v.get(1))) {
                self.ed.set_selection(vec![r, o]);
                self.ed.multi.align.spacing = crate::multispline::align::Spacing::Step;
                self.ed.multi.align.step = v.get(2).copied().unwrap_or(2.0);
                self.ed.multi.align_preview = true;
            }
        }
        let view: Vec<f64> = std::env::var("OPENMAPPER_MULTI_VIEW").unwrap_or_default().split(',').filter_map(|x| x.trim().parse().ok()).collect();
        let look = last + DVec2::new(view.get(3).copied().unwrap_or(0.0), view.get(4).copied().unwrap_or(0.0));
        let z = self.ed.doc.as_ref().map(|d| d.ground(look)).unwrap_or(0.0);
        self.cam.jump_to(DVec3::new(look.x, look.y, z), view.first().copied().unwrap_or(90.0));
        self.cam.pitch = view.get(1).copied().unwrap_or(70.0);
        self.cam.yaw = view.get(2).copied().unwrap_or(0.0);
    }
}
