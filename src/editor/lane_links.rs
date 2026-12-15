//! The lanes of the junction shown in the properties, for its lane connector: read at the tick,
//! which has the roads' models (the properties ask for them as they are drawn).

use super::*;

impl Editor {
    /// The lanes of the junction the properties asked for at their last frame (none asked:
    /// forgotten).
    pub(super) fn lane_links_tick(&mut self, assets: &mut Assets) {
        let Some((k, id)) = self.lane_links.want.take() else {
            self.lane_links.view = None;
            return;
        };
        let opts = self.junction_options.get(&id).cloned().unwrap_or_default();
        let arms = self.junction_road_arms(k, id);
        let view = self.doc.as_ref().and_then(|d| crate::junction::lane_view(d, assets, &arms, &opts));
        self.lane_links.view = view.map(|v| (id, v));
    }

    /// The roads a junction holds, by the ends at its helper points (its known helpers).
    fn junction_road_arms(&self, k: TileKey, id: i64) -> Vec<crate::junction::Arm> {
        let Some(doc) = self.doc.as_ref() else { return Vec::new() };
        let Some(o) = doc.object(k, id) else { return Vec::new() };
        let Some((abs, h)) = self.known_helpers.get(&o.file.to_lowercase()) else { return Vec::new() };
        let mut arms: Vec<crate::junction::Arm> = Vec::new();
        for a in selection::arms_of(doc, &selection::helper_points(doc, k, id, *abs, h)) {
            if let Some((ak, sid, at_end)) = selection::free_end_at(doc, a.pos.truncate()) {
                if !arms.iter().any(|x| x.id == sid && x.at_end == at_end) {
                    arms.push(crate::junction::Arm { key: ak, id: sid, at_end });
                }
            }
        }
        arms
    }
}
