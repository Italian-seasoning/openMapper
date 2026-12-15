//! Playing the light program: a cursor runs along the timeline (or is dragged along its
//! seconds), and the crossing's paths in the drawing and the signal heads linked to it on the
//! map show what each light shows at that second - the program as it stands in the window,
//! before it is saved.

use egui::{Color32, Pos2, RichText, Stroke};

use super::{aspect_color, CrossingPaths};
use crate::crossing_edit::Crossing;
use crate::doc::Sel;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::theme::pal;

const CURSOR: Color32 = Color32::from_rgb(250, 250, 250);

/// The cursor and whether it runs.
#[derive(Default)]
pub(super) struct Playback {
    /// Seconds into the cycle (None: nothing played, the map shows the program as saved).
    pub t: Option<f32>,
    pub playing: bool,
    /// The cursor is being dragged along the seconds.
    pub scrub: bool,
}

/// What a light with no phases shows: dark.
const DARK: i32 = 12;

/// The state each light shows `t` seconds into the cycle.
pub fn states_at(c: &Crossing, t: f32) -> Vec<i32> {
    let t = t.rem_euclid(c.cycle_len().max(1e-3));
    (0..c.lights.len()).map(|l| c.segments(l).into_iter().find(|s| t >= s.start && t < s.end).map(|s| s.state).unwrap_or(DARK)).collect()
}

/// The cursor across the timeline's rows, at `x` of its second.
pub(super) fn cursor(p: &egui::Painter, x: f32, rect: egui::Rect) {
    p.line_segment([Pos2::new(x, rect.top()), Pos2::new(x, rect.bottom())], Stroke::new(1.6, CURSOR));
    p.add(egui::Shape::convex_polygon(vec![Pos2::new(x - 5.0, rect.top()), Pos2::new(x + 5.0, rect.top()), Pos2::new(x, rect.top() + 7.0)], CURSOR, Stroke::NONE));
}

impl CrossingPaths {
    /// The cursor moved on by the frame's time while it runs.
    pub(super) fn play_tick(&mut self, ctx: &egui::Context) {
        let Some(c) = self.sheet.as_ref().map(|s| s.crossing.cycle_len()) else { return };
        if !self.play.playing {
            return;
        }
        let dt = ctx.input(|i| i.stable_dt).min(0.25);
        self.play.t = Some((self.play.t.unwrap_or(0.0) + dt).rem_euclid(c.max(1e-3)));
        ctx.request_repaint();
    }

    /// Play, pause and stop, and the second the cursor is at.
    pub(super) fn play_controls(&mut self, ui: &mut egui::Ui) {
        let p = &mut self.play;
        let (icon, hint) = if p.playing { (Icon::Pause, tr("Pause", "Пауза")) } else { (Icon::Play, tr("Play the program: the drawing and the signal heads on the map show each second of it", "Проиграть программу: рисунок и светофоры на карте показывают каждую её секунду")) };
        if icons::small(ui, icon, hint).clicked() {
            p.playing = !p.playing;
            p.t.get_or_insert(0.0);
        }
        if p.t.is_some() && icons::small(ui, Icon::Stop, tr("Stop: the map shows the lights as the game runs them again", "Стоп: карта снова показывает светофоры, как их ведёт игра")).clicked() {
            *p = Playback::default();
        }
        if let Some(t) = p.t {
            ui.label(RichText::new(format!("{t:.1} s")).monospace().small().color(pal().text_dim));
        }
    }

    /// What the map's signal heads linked to the open crossing show while it is played: the
    /// crossing object's IDCode and each light's state.
    pub fn preview(&self) -> Option<(i64, Vec<i32>)> {
        let (Some(Sel::Object(_, id)), Some(t), Some(sheet)) = (self.target, self.play.t, self.sheet.as_ref()) else { return None };
        Some((id, states_at(&sheet.crossing, t)))
    }

    /// The colour a path waiting at a light is marked with at the cursor (None: not played,
    /// or the path waits at none).
    pub(super) fn path_light(&self, c: &Crossing, light: Option<i32>) -> Option<Color32> {
        let t = self.play.t?;
        let l = usize::try_from(light?).ok()?;
        states_at(c, t).get(l).map(|s| aspect_color(*s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_light_shows_its_phase_at_the_cursor() {
        let mut c = Crossing::default();
        let light = |phases: &[(i32, f32)]| omsi_scenery::TrafficLight { phases: phases.iter().map(|(s, d)| omsi_scenery::TrafficLightPhase { state: *s, duration: *d }).collect(), ..Default::default() };
        c.lights = vec![light(&[(6, 10.0), (9, 3.0), (0, 17.0)]), light(&[(0, 15.0), (6, 15.0)])];
        assert_eq!(states_at(&c, 0.0), vec![6, 0]);
        assert_eq!(states_at(&c, 11.0), vec![9, 0]);
        assert_eq!(states_at(&c, 20.0), vec![0, 6]);
        // (the cursor comes round: the cycle is 30 s)
        assert_eq!(states_at(&c, 41.0), vec![9, 0]);
    }
}
