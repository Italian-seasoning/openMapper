//! New route from a signal (the Signal routes window): the signal picked with the pipette in
//! the view, the rails searched from it in the way it faces to the next signals, a signal or
//! a track piece picked on the map, the ways listed with the switch branches each takes, the
//! one chosen drawn in orange and the others thin, and the route made in one step. The
//! route shown in the Signal routes window is drawn the same way, its switches marked.

use egui::{Color32, RichText, Stroke, Vec2};
use glam::DVec3;
use omsi_map::ailists::SignalRoute;

use crate::doc::{tile_origin, Document, Sel};
use crate::editor::{Editor, Tool};
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::install::Roots;
use crate::library::Library;
use crate::signal_route_finder::{self as finder, Options, Problem, Search, SignalAt, SwitchPass, Target};
use crate::theme::pal;
use crate::timetable::network::{Network, PathKey};
use crate::ui::prop_row;

/// What the next click on the map picks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pick {
    Signal,
    TargetSignal,
    Track,
    Distant,
    Next,
}

/// Where the route ends.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Aim {
    Next,
    Signal,
    Track,
}

const ORANGE: Color32 = Color32::from_rgb(255, 140, 26);

#[derive(Default)]
pub struct Finder {
    /// The planning window.
    pub open: bool,
    signal: Option<SignalAt>,
    aim: Option<Aim>,
    target_signal: Option<SignalAt>,
    target_track: Option<PathKey>,
    overlap: usize,
    speed: Option<f32>,
    distant: Option<i64>,
    next: Option<i64>,
    kind: i32,
    pick: Option<Pick>,
    /// The rails, with the map's revision they were read at.
    net: Option<(u64, Network)>,
    search: Option<Search>,
    chosen: usize,
    stale: bool,
    /// The route the Signal routes window shows (its pieces, the revision they were found
    /// at) and the switches it passes.
    shown_for: Option<(u64, Vec<[i64; 4]>)>,
    shown_lanes: Vec<usize>,
    pub route_switches: Vec<SwitchPass>,
    /// What the view draws: lines (world points, colour, width) and marks with a text.
    lines: Vec<(Vec<DVec3>, Color32, f32)>,
    marks: Vec<(DVec3, String)>,
}

/// A signal of the map where it stands, facing the way of the trains it stands for: an
/// object, or one of a row along a track.
pub fn signal_at(doc: &Document, sel: Sel) -> Option<SignalAt> {
    match sel {
        Sel::Object(k, id) => {
            let o = doc.object(k, id)?;
            Some(SignalAt { id, at: tile_origin(k) + glam::DVec2::new(o.pos[0], o.pos[1]), heading: o.rot[0] })
        }
        Sel::Attached(k, id) => {
            let a = doc.attachment(k, id)?;
            let first = crate::selection::attachment_first(doc, k, id)?;
            Some(SignalAt { id, at: first.pose.pos.truncate(), heading: crate::selection::attachment_world_rot(doc, k, a) })
        }
        Sel::Spline(..) => None,
    }
}

/// A file that is a railway signal by its name (`Hl-HSig`, `Sv_ESig`, "signal"; not a sign).
pub fn looks_like_signal(rel: &str) -> bool {
    let r = rel.to_lowercase();
    r.contains("signal") || (r.contains("sig") && !r.contains("sign"))
}

/// The signals a way may end at: what looks like a signal, and every signal with a route.
fn signals_of(doc: &Document, lib: &Library, routes: &[SignalRoute]) -> Vec<SignalAt> {
    let named = |file: &str| looks_like_signal(file) || lib.find(file).map(|a| looks_like_signal(&a.name)).unwrap_or(false);
    let mut out = Vec::new();
    for (k, t) in &doc.tiles {
        for o in &t.tile.objects {
            if named(&o.file) || routes.iter().any(|r| r.signal.0 == o.id) {
                out.extend(signal_at(doc, Sel::Object(*k, o.id)));
            }
        }
        for a in &t.tile.spline_attachments {
            if named(&a.file) || routes.iter().any(|r| r.signal.0 == a.id) {
                out.extend(signal_at(doc, Sel::Attached(*k, a.id)));
            }
        }
    }
    out
}

/// The way a piece of a switch takes, for the list.
fn branch(s: &SwitchPass) -> String {
    let how = if s.turns_off { tr("turning off", "на ответвление") } else { tr("straight on", "прямо") };
    format!("{} {} ({} {}, {how})", tr("switch", "стрелка"), s.key.id, tr("path", "путь"), s.key.path)
}

impl Finder {
    /// Begin a new route (the signal selected in the view, if one is).
    pub fn start(&mut self, ed: &Editor) {
        *self = Finder { net: self.net.take(), shown_for: self.shown_for.take(), shown_lanes: std::mem::take(&mut self.shown_lanes), route_switches: std::mem::take(&mut self.route_switches), ..Default::default() };
        self.open = true;
        self.aim = Some(Aim::Next);
        self.stale = true;
        let sel = ed.selection();
        match (ed.doc.as_ref(), sel.as_slice()) {
            (Some(doc), [s]) => self.signal = signal_at(doc, *s),
            _ => self.pick = Some(Pick::Signal),
        }
    }

    /// The rails of the map, read again when the map changed.
    fn net(&mut self, doc: &Document, roots: &Roots) -> &Network {
        let rev = doc.content_rev();
        if self.net.as_ref().map(|n| n.0 != rev).unwrap_or(true) {
            let mut files = crate::timetable::network::Files::new(vec![roots.content.clone(), roots.omsi.clone()]);
            self.net = Some((rev, Network::build(doc, &mut files)));
            self.stale = true;
            self.shown_for = None;
        }
        &self.net.as_ref().unwrap().1
    }

    /// The route the Signal routes window shows, drawn on the map with its switches.
    pub fn show_route(&mut self, ed: &Editor, roots: &Roots, route: Option<&SignalRoute>) {
        let Some(doc) = ed.doc.as_ref() else { return };
        let Some(r) = route else {
            self.shown_for = None;
            self.shown_lanes.clear();
            self.route_switches.clear();
            return;
        };
        let rev = doc.content_rev();
        if self.shown_for.as_ref().map(|s| s.0 == rev && s.1 == r.entries).unwrap_or(false) {
            return;
        }
        let pieces: Vec<(i64, i64)> = r.entries.iter().map(|e| (e[0], e[1])).collect();
        let net = self.net(doc, roots);
        let lanes = finder::lanes_of(net, &pieces);
        let switches = finder::switches(net, &lanes);
        self.shown_lanes = lanes;
        self.route_switches = switches;
        self.shown_for = Some((rev, r.entries.clone()));
    }

    /// The switches the shown route passes, for its details.
    pub fn switches_ui(&self, ui: &mut egui::Ui) {
        if self.route_switches.is_empty() {
            return;
        }
        let list: Vec<String> = self.route_switches.iter().map(branch).collect();
        ui.label(RichText::new(format!("{}: {}", tr("Switches", "Стрелки"), list.join(", "))).small().color(ORANGE));
    }

    /// The planning window; "Create route" adds the route to `routes` (the Signal routes
    /// window makes it one step) and makes it the current one.
    pub fn window(&mut self, ctx: &egui::Context, ed: &mut Editor, lib: &Library, roots: &Roots, routes: &mut Vec<SignalRoute>, current: &mut Option<usize>) {
        self.lines.clear();
        self.marks.clear();
        if !self.open {
            if self.pick.take().is_some() {
                ed.pick_mode = false;
            }
            self.draw_shown();
            return;
        }
        self.take_pick(ctx, ed, roots, routes);
        let Some(doc) = ed.doc.as_ref() else { return };
        let net_rev = doc.content_rev();
        if self.stale || self.net.as_ref().map(|n| n.0 != net_rev).unwrap_or(true) {
            self.research(doc, lib, roots, routes);
        }
        let mut open = self.open;
        let mut create = false;
        egui::Window::new(icons::labelled(Icon::Route, tr("New signal route", "Новый маршрут сигнала"))).id(egui::Id::new("new signal route")).open(&mut open).default_pos([360.0, 140.0]).default_size([420.0, 480.0]).resizable(true).show(ctx, |ui| {
            let name = |id: i64| crate::ui_signals::name_of(ed, lib, id);
            let picking = |ui: &mut egui::Ui, me: &mut Option<Pick>, what: Pick| {
                let on = *me == Some(what);
                let r = ui.add(egui::Button::new(Icon::Dropper.text(15.0)).selected(on)).on_hover_text(tr("Pick it in the view", "Выбрать в окне вида"));
                if r.clicked() {
                    *me = if on { None } else { Some(what) };
                }
            };
            egui::Grid::new("new route").num_columns(2).spacing(Vec2::new(8.0, 6.0)).show(ui, |ui| {
                prop_row(ui, tr("Signal", "Сигнал"), |ui| {
                    ui.label(self.signal.map(|s| name(s.id)).unwrap_or_else(|| tr("none", "нет").to_string()));
                    picking(ui, &mut self.pick, Pick::Signal);
                });
                prop_row(ui, tr("Ends at", "Заканчивается"), |ui| {
                    ui.vertical(|ui| {
                        let before = self.aim;
                        ui.radio_value(&mut self.aim, Some(Aim::Next), tr("the next signal", "у следующего сигнала"));
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut self.aim, Some(Aim::Signal), tr("the signal", "у сигнала"));
                            ui.label(self.target_signal.map(|s| name(s.id)).unwrap_or_default());
                            picking(ui, &mut self.pick, Pick::TargetSignal);
                        });
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut self.aim, Some(Aim::Track), tr("the track piece", "на участке пути"));
                            ui.label(self.target_track.map(|k| format!("{} · {} {}", k.id, tr("path", "путь"), k.path)).unwrap_or_default());
                            picking(ui, &mut self.pick, Pick::Track);
                        });
                        if self.aim != before {
                            self.stale = true;
                        }
                    });
                });
                prop_row(ui, tr("Overlap", "Перекрытие"), |ui| {
                    if ui.add(egui::DragValue::new(&mut self.overlap).range(0..=8).suffix(format!(" {}", tr("pieces", "участков")))).on_hover_text(tr("Track pieces past the target signal the route keeps clear too", "Участки за целевым сигналом, которые маршрут тоже держит свободными")).changed() {
                        self.stale = true;
                    }
                });
            });
            ui.separator();
            match &self.search {
                Some(s) if !s.ways.is_empty() => {
                    ui.label(RichText::new(tr("Ways over the rails (the one chosen in orange):", "Пути по рельсам (выбранный оранжевым):")).small().color(pal().text_dim));
                    let net = &self.net.as_ref().unwrap().1;
                    let mut pick_way = None;
                    egui::ScrollArea::vertical().id_salt("ways").max_height(160.0).auto_shrink([false, true]).show(ui, |ui| {
                        for (i, w) in s.ways.iter().enumerate() {
                            let sw: Vec<String> = finder::switches(net, &w.lanes).iter().map(branch).collect();
                            let end = w.end_signal.map(|id| format!(" → {}", name(id))).unwrap_or_default();
                            let text = format!("{}. {:.0} m · {} {}{end}{}", i + 1, w.length, w.lanes.len() - w.overlap, tr("pieces", "участков"), if sw.is_empty() { String::new() } else { format!(" · {}", sw.join(", ")) });
                            if ui.selectable_label(self.chosen == i, text).clicked() {
                                pick_way = Some(i);
                            }
                        }
                    });
                    if s.more {
                        ui.label(RichText::new(tr("There may be more ways: pick a track piece to end at for another one.", "Путей может быть больше: выберите участок пути, на котором закончить, для другого.")).small().color(pal().text_dim));
                    }
                    if let Some(i) = pick_way {
                        self.chosen = i;
                        self.next = s.ways[i].end_signal.or(self.next);
                    }
                }
                Some(s) => {
                    let why = match s.problem {
                        Some(Problem::NoTrack) => tr("No rail runs beside the signal (within 6 m) in the way it faces.", "Рядом с сигналом (до 6 м) нет рельсов в ту сторону, куда он смотрит."),
                        Some(Problem::TargetNoTrack) => tr("The target has no rail beside it.", "У цели нет рельсов рядом."),
                        Some(Problem::TooFar) => tr("No way within 5 km.", "Нет пути в пределах 5 км."),
                        _ => tr("No rail leads there from the signal in the way it faces.", "От сигнала в его сторону туда не ведут рельсы."),
                    };
                    ui.label(RichText::new(why).color(pal().warn));
                }
                None => {
                    ui.label(RichText::new(tr("Pick the signal in the view.", "Выберите сигнал в окне вида.")).color(pal().text_dim));
                }
            }
            ui.separator();
            egui::Grid::new("new route details").num_columns(2).spacing(Vec2::new(8.0, 6.0)).show(ui, |ui| {
                for (label, what) in [(tr("Next signal", "Следующий сигнал"), Pick::Next), (tr("Distant signal", "Предсигнал"), Pick::Distant)] {
                    prop_row(ui, label, |ui| {
                        let v = if what == Pick::Next { &mut self.next } else { &mut self.distant };
                        ui.label(v.map(name).unwrap_or_else(|| tr("none", "нет").to_string()));
                        picking(ui, &mut self.pick, what);
                        let v = if what == Pick::Next { &mut self.next } else { &mut self.distant };
                        if v.is_some() && icons::small(ui, Icon::Close, tr("None", "Нет")).clicked() {
                            *v = None;
                        }
                    });
                }
                prop_row(ui, tr("Speed limit", "Ограничение"), |ui| {
                    let mut on = self.speed.is_some();
                    if ui.checkbox(&mut on, "").changed() {
                        self.speed = on.then_some(40.0);
                    }
                    if let Some(v) = &mut self.speed {
                        ui.add(egui::DragValue::new(v).range(5.0..=300.0).suffix(" km/h"));
                    }
                });
                prop_row(ui, tr("Kind", "Вид"), |ui| {
                    ui.add(egui::DragValue::new(&mut self.kind).range(0..=9)).on_hover_text(tr("OMSI's route kind (the stock maps have 0 and 1)", "Вид маршрута OMSI (на стоковых картах 0 и 1)"));
                });
            });
            ui.add_space(6.0);
            let can = self.signal.is_some() && self.search.as_ref().map(|s| self.chosen < s.ways.len()).unwrap_or(false);
            if ui.add_enabled(can, egui::Button::new(icons::labelled(Icon::Add, tr("Create route", "Создать маршрут")))).clicked() {
                create = true;
            }
        });
        if create {
            if let (Some(sig), Some(s), Some((_, net))) = (self.signal, self.search.as_ref(), self.net.as_ref()) {
                let way = &s.ways[self.chosen];
                routes.push(SignalRoute {
                    kind: self.kind,
                    // (proceed, or proceed slowly with a speed limit)
                    signal: (sig.id, if self.speed.is_some() { 2 } else { 1 }),
                    entries: way.pieces(net).into_iter().map(|(id, p)| [id, p, 0, 0]).collect(),
                    dist_signal: self.distant,
                    next_signal: self.next,
                    speed_limit: self.speed,
                });
                *current = Some(routes.len() - 1);
                open = false;
            }
        }
        if !open {
            self.open = false;
            self.search = None;
            if self.pick.take().is_some() {
                ed.pick_mode = false;
            }
        }
        self.draw_plan();
    }

    /// While picking: the click the editor noted (its pick mode selects and moves nothing).
    fn take_pick(&mut self, ctx: &egui::Context, ed: &mut Editor, roots: &Roots, routes: &[SignalRoute]) {
        let Some(what) = self.pick else { return };
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.pick = None;
            ed.pick_mode = false;
            return;
        }
        ed.pick_mode = true;
        if ed.tool != Tool::Select {
            ed.set_tool(Tool::Select);
        }
        let Some((hit, at)) = ed.picked.take() else { return };
        let Some(doc) = ed.doc.as_ref() else { return };
        let signal = hit.and_then(|s| signal_at(doc, s));
        let done = match what {
            Pick::Signal => signal.map(|s| {
                self.signal = Some(s);
                // (the distant signal and the kind its other routes agree on)
                let own: Vec<&SignalRoute> = routes.iter().filter(|r| r.signal.0 == s.id).collect();
                self.distant = if own.iter().any(|r| r.dist_signal == Some(s.id)) {
                    Some(s.id)
                } else {
                    own.first().and_then(|r| r.dist_signal).filter(|d| own.iter().all(|r| r.dist_signal == Some(*d)))
                };
                self.kind = own.last().map(|r| r.kind).unwrap_or(0);
            }),
            Pick::TargetSignal => signal.map(|s| {
                self.target_signal = Some(s);
                self.aim = Some(Aim::Signal);
            }),
            Pick::Next => signal.map(|s| self.next = Some(s.id)),
            Pick::Distant => signal.map(|s| self.distant = Some(s.id)),
            Pick::Track => match at {
                Some(p) => {
                    let net = self.net(doc, roots);
                    finder::nearest_track(net, p.truncate(), 8.0).map(|l| net.lanes[l].key).map(|k| {
                        self.target_track = Some(k);
                        self.aim = Some(Aim::Track);
                    })
                }
                None => None,
            },
        };
        if done.is_some() {
            self.pick = None;
            ed.pick_mode = false;
            self.stale = true;
        } else {
            ed.toast(if what == Pick::Track { tr("No track there: click on a rail", "Там нет пути: щёлкните по рельсам") } else { tr("Not a signal: click on one", "Это не сигнал: щёлкните по сигналу") });
        }
    }

    /// Search the ways again.
    fn research(&mut self, doc: &Document, lib: &Library, roots: &Roots, routes: &[SignalRoute]) {
        self.stale = false;
        let Some(sig) = self.signal else {
            self.search = None;
            return;
        };
        let target = match self.aim {
            Some(Aim::Signal) => match self.target_signal {
                Some(t) => Target::Signal(t),
                None => {
                    self.search = None;
                    return;
                }
            },
            Some(Aim::Track) => match self.target_track {
                Some(k) => Target::Track(k),
                None => {
                    self.search = None;
                    return;
                }
            },
            _ => Target::Next(signals_of(doc, lib, routes)),
        };
        let opts = Options { overlap: self.overlap, ..Default::default() };
        let net = self.net(doc, roots);
        let s = finder::find(net, &sig, &target, &opts);
        self.chosen = 0;
        if let Some(w) = s.ways.first() {
            self.next = w.end_signal.or(self.next);
        }
        self.search = Some(s);
    }

    /// The plan on the map: the chosen way in orange, its overlap paler, the others thin,
    /// its switches marked.
    fn draw_plan(&mut self) {
        let (Some(s), Some((_, net))) = (self.search.as_ref(), self.net.as_ref()) else {
            self.draw_shown();
            return;
        };
        let line = |l: usize| net.lanes[l].pts.iter().map(|p| *p + DVec3::Z * 0.3).collect::<Vec<_>>();
        for w in s.ways.iter().enumerate().filter(|(i, _)| *i != self.chosen).map(|(_, w)| w) {
            for &l in &w.lanes {
                self.lines.push((line(l), Color32::from_rgba_unmultiplied(150, 190, 255, 170), 1.5));
            }
        }
        if let Some(w) = s.ways.get(self.chosen) {
            for (k, &l) in w.lanes.iter().enumerate() {
                let over = k >= w.lanes.len() - w.overlap;
                self.lines.push((line(l), if over { ORANGE.gamma_multiply(0.55) } else { ORANGE }, if over { 3.0 } else { 4.5 }));
            }
            for sw in finder::switches(net, &w.lanes) {
                self.marks.push((sw.at.extend(net.lanes[w.lanes[0]].pts[0].z + 0.3), branch(&sw)));
            }
        }
        if let Some(sig) = self.signal {
            self.marks.push((sig.at.extend(s.signal_track.map(|l| net.lanes[l].pts[0].z).unwrap_or(0.0)), tr("signal", "сигнал").to_string()));
        }
    }

    /// The route the Signal routes window shows, in orange, its switches marked.
    fn draw_shown(&mut self) {
        let Some((_, net)) = self.net.as_ref() else { return };
        if self.shown_for.is_none() {
            return;
        }
        for &l in &self.shown_lanes {
            self.lines.push((net.lanes[l].pts.iter().map(|p| *p + DVec3::Z * 0.3).collect(), ORANGE, 4.0));
        }
        for sw in &self.route_switches {
            let z = net.lanes.iter().find(|l| l.key == sw.key).map(|l| l.pts[0].z).unwrap_or(0.0);
            self.marks.push((sw.at.extend(z + 0.3), branch(sw)));
        }
    }

    /// Draw the lines and marks over the view.
    pub fn paint(&self, ctx: &egui::Context, cam: &crate::camera::Camera, view: egui::Rect) {
        if (self.lines.is_empty() && self.marks.is_empty()) || !view.is_positive() {
            return;
        }
        let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("signal route"))).with_clip_rect(view);
        let to_screen = |p: DVec3| crate::selection::project(cam, p, view.width(), view.height()).map(|(x, y)| view.min + Vec2::new(x, y));
        for (pts, color, width) in &self.lines {
            let mut run: Vec<egui::Pos2> = Vec::new();
            for p in pts {
                match to_screen(*p) {
                    Some(q) => run.push(q),
                    None => {
                        if run.len() > 1 {
                            painter.line(std::mem::take(&mut run), Stroke::new(*width, *color));
                        }
                        run.clear();
                    }
                }
            }
            if run.len() > 1 {
                painter.line(run, Stroke::new(*width, *color));
            }
        }
        let font = egui::FontId::proportional(11.0);
        for (p, text) in &self.marks {
            let Some(q) = to_screen(*p) else { continue };
            painter.circle(q, 6.0, Color32::WHITE, Stroke::new(2.0, ORANGE));
            let galley = painter.layout_no_wrap(text.clone(), font.clone(), Color32::WHITE);
            let r = egui::Rect::from_min_size(q + Vec2::new(9.0, -galley.size().y * 0.5 - 1.0), galley.size() + Vec2::new(6.0, 2.0));
            painter.rect_filled(r, egui::CornerRadius::same(3), Color32::from_rgba_unmultiplied(30, 30, 30, 190));
            painter.galley(r.min + Vec2::new(3.0, 1.0), galley, Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signals_are_told_from_signs_by_their_names() {
        assert!(looks_like_signal("Sceneryobjects\\Signals\\Hl-HSig_4.5m.sco"));
        assert!(looks_like_signal("Sceneryobjects\\Railroad\\Sv_ESig_3L.sco"));
        assert!(looks_like_signal("Sceneryobjects\\Tram\\signal_F1.sco"));
        assert!(!looks_like_signal("Sceneryobjects\\Signs\\sign_stop.sco"));
        assert!(!looks_like_signal("Sceneryobjects\\Signpost\\post.sco"));
    }
}
