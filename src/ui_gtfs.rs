//! Import GTFS (Map menu): a transit agency's published timetable read from its zip, and its
//! stops put down on the map, its routes made lines with their trips and its departures of
//! a day the lines' tours. One window: open the file, untick what is not wanted, Import.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use egui::RichText;
use glam::DVec2;

use crate::assets::Assets;
use crate::doc::tile_of;
use crate::editor::Editor;
use crate::geo::Georef;
use crate::gtfs::{self, apply, Choice, Day, Feed, Kind, Plan};
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::install::Roots;
use crate::library::Library;
use crate::theme::pal;
use crate::timetable::ALL_DAYS;

/// Which day's trips are imported.
#[derive(Clone, Copy, PartialEq)]
enum Days {
    /// The weekday with the most trips, its tours running every day.
    Busiest,
    /// The busiest weekday, Saturday and Sunday, each with its own tours.
    Week,
    /// A date given, its tours running every day.
    Date,
}

pub struct GtfsUi {
    pub open: bool,
    rx: Option<Receiver<Result<(PathBuf, Feed), String>>>,
    feed: Option<(PathBuf, Feed)>,
    status: Option<(String, bool)>,
    /// Bus, trolleybus, tram, other: taken or not.
    kinds: [bool; 4],
    /// The routes ticked (indices into the feed's).
    routes: HashSet<usize>,
    /// Each route's trips coming near the map (any day).
    route_trips: Vec<usize>,
    /// The feed's busiest weekday, Saturday and Sunday.
    busiest: [Option<i32>; 3],
    days: Days,
    date: String,
    exact: bool,
    at_road: bool,
    lines: bool,
    /// Stops this near the map's edge are left out (m).
    margin: f64,
    stop_type: Option<String>,
    /// What the choices make, worked out when they change.
    preview: Option<(String, Plan)>,
    /// Asked for: import this (the app has the assets).
    run: Option<(Plan, apply::Options)>,
    report: Option<String>,
}

impl Default for GtfsUi {
    fn default() -> Self {
        GtfsUi {
            open: false,
            rx: None,
            feed: None,
            status: None,
            kinds: [true, true, false, false],
            routes: HashSet::new(),
            route_trips: Vec::new(),
            busiest: [None; 3],
            days: Days::Busiest,
            date: String::new(),
            exact: true,
            at_road: true,
            lines: true,
            margin: 20.0,
            stop_type: None,
            preview: None,
            run: None,
            report: None,
        }
    }
}

fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Bus => tr("Bus", "Автобус"),
        Kind::Trolleybus => tr("Trolleybus", "Троллейбус"),
        Kind::Tram => tr("Tram", "Трамвай"),
        Kind::Other => tr("Other", "Другое"),
    }
}

fn weekday_name(d: usize) -> &'static str {
    [tr("Monday", "понедельник"), tr("Tuesday", "вторник"), tr("Wednesday", "среда"), tr("Thursday", "четверг"), tr("Friday", "пятница"), tr("Saturday", "суббота"), tr("Sunday", "воскресенье")][d % 7]
}

/// A day as "2026-01-07, Wednesday".
fn day_text(day: i32) -> String {
    format!("{}, {}", gtfs::date_text(day), weekday_name(gtfs::weekday(day)))
}

impl GtfsUi {
    /// The days whose trips are imported, with the days of the week their tours run on.
    fn chosen_days(&self) -> Vec<Day> {
        let b = self.busiest;
        match self.days {
            Days::Busiest => b[0].map(|d| vec![Day { date: d, mask: ALL_DAYS }]).unwrap_or_default(),
            Days::Week => [(b[0], gtfs::MON_FRI), (b[1], gtfs::SATURDAY), (b[2], gtfs::SUNDAY)].into_iter().filter_map(|(d, mask)| d.map(|date| Day { date, mask })).collect(),
            Days::Date => gtfs::parse_date(&self.date).map(|d| vec![Day { date: d, mask: ALL_DAYS }]).unwrap_or_default(),
        }
    }

    fn pick(&mut self, ed: &Editor, georef: &Georef, folder: bool) {
        let dialog = rfd::FileDialog::new().set_title(tr("Import GTFS", "Импорт GTFS"));
        let path = if folder { dialog.pick_folder() } else { dialog.add_filter("GTFS", &["zip"]).pick_file() };
        let Some(path) = path else { return };
        // (only what lies within a kilometre or so of the map's tiles is kept)
        let Some(b) = crate::ui_osm::bbox(ed, georef) else { return };
        let pad = 0.01;
        let b = [b[0] - pad, b[1] - pad, b[2] + pad, b[3] + pad];
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let read = gtfs::files_of(&path).and_then(|files| Feed::read(&files, |la, lo| la >= b[0] && la <= b[2] && lo >= b[1] && lo <= b[3]));
            let _ = tx.send(read.map(|f| (path, f)));
        });
        self.rx = Some(rx);
        self.feed = None;
        self.preview = None;
        self.report = None;
        self.status = Some((tr("Reading the feed…", "Чтение фида…").into(), false));
    }

    fn loaded(&mut self, path: PathBuf, feed: Feed) {
        self.route_trips = vec![0; feed.routes.len()];
        for t in feed.trips.iter().filter(|t| !t.calls.is_empty()) {
            self.route_trips[t.route] += 1;
        }
        self.routes = (0..feed.routes.len()).filter(|r| self.route_trips[*r] > 0).collect();
        let near = feed.stops.iter().filter(|s| s.near).count();
        let near_routes = self.routes.len();
        self.status = Some((format!("{} {} · {} {}", near, tr("stops near the map", "остановок у карты"), near_routes, tr("routes through it", "маршрутов через неё")), near_routes == 0));
        self.busiest = [feed.busiest(|d| d < 5), feed.busiest(|d| d == 5), feed.busiest(|d| d == 6)];
        if let Some(d) = self.busiest[0] {
            self.date = gtfs::date_text(d);
        }
        self.feed = Some((path, feed));
        self.preview = None;
    }

    pub fn window(&mut self, ctx: &egui::Context, ed: &mut Editor, lib: &Library, georef: Option<Georef>) {
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(Ok((path, feed))) => {
                    self.rx = None;
                    self.loaded(path, feed);
                }
                Ok(Err(e)) => {
                    self.rx = None;
                    self.status = Some((format!("{}: {e}", tr("Could not read the feed", "Не удалось прочитать фид")), true));
                }
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            }
        }
        if !self.open {
            return;
        }
        let mut open = self.open;
        egui::Window::new(icons::labelled(Icon::Bus, tr("Import GTFS", "Импорт GTFS"))).id(egui::Id::new("gtfs import")).open(&mut open).default_pos([380.0, 110.0]).default_size([400.0, 640.0]).resizable(true).vscroll(true).show(ctx, |ui| {
            ui.label(RichText::new(tr("A transit agency's GTFS timetable (a .zip): its stops put down at the roads of the map, its routes made lines with their trips, and its departures of a day the lines' tours. Build the roads first.", "Расписание перевозчика в формате GTFS (.zip): его остановки ставятся у дорог карты, маршруты становятся линиями с рейсами, а отправления дня: выходами линий. Сначала постройте дороги.")).small().color(pal().text_dim));
            ui.add_space(4.0);
            let Some(g) = georef else {
                ui.label(RichText::new(tr("The map does not lie on the Earth yet: place it in Real place (Map menu, I) first.", "Карта ещё не привязана к Земле: сначала разместите её в «Реальное место» (меню Карта, I).")).color(pal().warn));
                return;
            };
            let busy = self.rx.is_some();
            let has_map = ed.doc.as_ref().map(|d| !d.tiles.is_empty()).unwrap_or(false);
            ui.horizontal(|ui| {
                if ui.add_enabled(!busy && has_map, egui::Button::new(icons::labelled(Icon::Import, tr("Open a GTFS zip…", "Открыть GTFS (.zip)…")))).clicked() {
                    self.pick(ed, &g, false);
                }
                if ui.add_enabled(!busy && has_map, egui::Button::new(icons::labelled(Icon::Folder, tr("A folder…", "Папка…")))).on_hover_text(tr("A GTFS feed unpacked into a folder", "GTFS, распакованный в папку")).clicked() {
                    self.pick(ed, &g, true);
                }
                if busy {
                    ui.spinner();
                }
            });
            if let Some((t, err)) = &self.status {
                ui.label(RichText::new(t).small().color(if *err { pal().error } else { pal().text_dim }));
            }
            let Some((path, feed)) = &self.feed else { return };
            let file = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
            let mut about = file;
            if !feed.agencies.is_empty() {
                about = format!("{} · {}", feed.agencies.join(", "), about);
            }
            if let Some((a, b)) = feed.span() {
                about += &format!(" · {} – {}", gtfs::date_text(a), gtfs::date_text(b));
            }
            ui.label(RichText::new(about).color(pal().text_strong));
            ui.add_space(6.0);

            // the vehicles
            ui.horizontal_wrapped(|ui| {
                ui.label(tr("Vehicles", "Транспорт"));
                for (i, k) in Kind::ALL.iter().enumerate() {
                    let n = (0..feed.routes.len()).filter(|r| feed.routes[*r].kind == *k && self.route_trips[*r] > 0).count();
                    if n > 0 {
                        crate::ui::check(ui, &mut self.kinds[i], format!("{} ({n})", kind_label(*k)));
                    }
                }
            });
            // the day
            ui.label(tr("Day", "День"));
            let days = self.chosen_days();
            ui.indent("gtfs days", |ui| {
                ui.radio_value(&mut self.days, Days::Busiest, tr("The busiest weekday, every day", "Самый загруженный будний день, на каждый день")).on_hover_text(tr("The weekday of the feed with the most trips; its tours run every day", "Будний день фида с наибольшим числом рейсов; его выходы работают каждый день"));
                ui.radio_value(&mut self.days, Days::Week, tr("Weekdays, Saturday and Sunday", "Будни, суббота и воскресенье")).on_hover_text(tr("The busiest of each, each with its own tours (Sunday's on holidays too)", "Самый загруженный день каждого вида, у каждого свои выходы (воскресные и в праздники)"));
                ui.horizontal(|ui| {
                    ui.radio_value(&mut self.days, Days::Date, tr("On a date", "В дату"));
                    let r = ui.add(egui::TextEdit::singleline(&mut self.date).desired_width(96.0).hint_text("2026-01-07"));
                    if r.changed() {
                        self.days = Days::Date;
                    }
                });
                if days.is_empty() {
                    ui.label(RichText::new(tr("No such day in the feed's calendar", "Такого дня нет в календаре фида")).small().color(pal().warn));
                } else {
                    ui.label(RichText::new(days.iter().map(|d| day_text(d.date)).collect::<Vec<_>>().join(" · ")).small().color(pal().text_dim));
                }
            });
            // the routes
            ui.add_space(4.0);
            let mut list: Vec<usize> = (0..feed.routes.len()).filter(|r| self.route_trips[*r] > 0 && self.kinds[Kind::ALL.iter().position(|k| *k == feed.routes[*r].kind).unwrap_or(3)]).collect();
            list.sort_by(|a, b| natural(feed.routes[*a].number(), feed.routes[*b].number()));
            ui.horizontal(|ui| {
                ui.label(format!("{} ({}/{})", tr("Routes", "Маршруты"), list.iter().filter(|r| self.routes.contains(r)).count(), list.len()));
                if ui.small_button(tr("All", "Все")).clicked() {
                    self.routes.extend(list.iter().copied());
                }
                if ui.small_button(tr("None", "Ни одного")).clicked() {
                    for r in &list {
                        self.routes.remove(r);
                    }
                }
            });
            egui::ScrollArea::vertical().id_salt("gtfs routes").max_height(200.0).show(ui, |ui| {
                for r in &list {
                    let route = &feed.routes[*r];
                    let mut on = self.routes.contains(r);
                    let name = if route.short_name.is_empty() || route.long_name.is_empty() { route.number().to_string() } else { format!("{}  {}", route.short_name, route.long_name) };
                    if crate::ui::check(ui, &mut on, name).changed() {
                        if on {
                            self.routes.insert(*r);
                        } else {
                            self.routes.remove(r);
                        }
                    }
                }
            });
            // what to make
            ui.add_space(6.0);
            crate::ui::check(ui, &mut self.at_road, tr("Place stops at the nearest road", "Ставить остановки у ближайшей дороги")).on_hover_text(tr("Each stop at the kerb of the road beside it, on the side its buses go, as one placed by hand; a stop with no road within 25 m is left out. Off: each where the feed has it.", "Каждая остановка у обочины дороги рядом, на стороне, куда идут её автобусы, как поставленная вручную; остановки без дороги в 25 м пропускаются. Выключено: точно там, где в фиде."));
            ui.horizontal(|ui| {
                ui.label(tr("Leave out stops nearer the map's edge than", "Пропускать остановки ближе к краю карты, чем"));
                ui.add(egui::DragValue::new(&mut self.margin).range(0.0..=500.0).speed(1.0).suffix(" m"));
            });
            crate::ui::check(ui, &mut self.lines, tr("Make lines, trips and tours", "Создать линии, рейсы и выходы")).on_hover_text(tr("A line for each route, a trip for each way it goes through the map's stops (the way found along the roads), and the day's departures put into tours", "Линия на каждый маршрут, рейс на каждый его путь через остановки карты (путь по дорогам находится сам), а отправления дня раскладываются по выходам"));
            if self.lines {
                ui.indent("gtfs timetable", |ui| {
                    ui.radio_value(&mut self.exact, true, tr("Timetable from stop_times (exact)", "Расписание из stop_times (точное)")).on_hover_text(tr("Each departure at the feed's own time, the times at the stops too", "Каждое отправление в своё время по фиду, и время на остановках тоже"));
                    ui.radio_value(&mut self.exact, false, tr("By headway (first to last, evenly)", "По интервалу (с первого до последнего, равномерно)")).on_hover_text(tr("As many departures as the feed has, spread evenly from its first to its last", "Столько же отправлений, как в фиде, равномерно с первого до последнего"));
                });
            }
            // the stop object
            if self.stop_type.is_none() {
                self.stop_type = ed.object_type.clone().filter(|t| lib.find(t).map(|a| a.is_bus_stop).unwrap_or(false)).or_else(|| lib.find("Sceneryobjects\\Generic\\bus_stop.sco").map(|a| a.rel.clone())).or_else(|| lib.assets.iter().find(|a| a.is_bus_stop).map(|a| a.rel.clone()));
            }
            ui.horizontal(|ui| {
                ui.label(tr("Stop object", "Объект остановки"));
                let name = self.stop_type.as_ref().map(|t| lib.find(t).map(|a| a.name.clone()).unwrap_or_else(|| t.clone())).unwrap_or_else(|| tr("none in the catalogue", "нет в каталоге").into());
                ui.label(RichText::new(name).color(if self.stop_type.is_some() { pal().text_strong } else { pal().warn }));
                let pick = ed.object_type.clone().filter(|t| lib.find(t).map(|a| a.is_bus_stop).unwrap_or(false));
                let r = ui.add_enabled(pick.is_some(), egui::Button::new(icons::labelled(Icon::Dropper, tr("Use the chosen", "Взять выбранный"))).small());
                if r.on_hover_text(tr("The stop chosen in Game logic > Bus stops", "Остановка, выбранная в «Игровая логика > Остановки»")).clicked() {
                    self.stop_type = pick;
                }
            });

            // what it makes, worked out again when a choice changes
            let routes: HashSet<usize> = list.iter().copied().filter(|r| self.routes.contains(r)).collect();
            let tiles = ed.doc.as_ref().map(|d| d.tiles.len()).unwrap_or(0);
            let mut sorted: Vec<&usize> = routes.iter().collect();
            sorted.sort();
            let key = format!("{sorted:?} {days:?} {} {} {tiles}", self.exact, self.margin);
            if self.preview.as_ref().map(|p| p.0 != key).unwrap_or(true) {
                let choice = Choice { routes, days: days.clone(), exact: self.exact };
                let m = self.margin;
                let made = match ed.doc.as_ref() {
                    Some(doc) => gtfs::plan(feed, &choice, |s| {
                        let p = g.world(s.lat, s.lon);
                        [DVec2::ZERO, DVec2::new(m, 0.0), DVec2::new(-m, 0.0), DVec2::new(0.0, m), DVec2::new(0.0, -m)].iter().all(|d| doc.tiles.contains_key(&tile_of(p + *d))).then_some(p)
                    }),
                    None => Plan::default(),
                };
                self.preview = Some((key, made));
            }
            let Some((_, plan)) = &self.preview else { return };
            ui.add_space(6.0);
            let mut text = format!("{} {}", tr("Stops on the map:", "Остановок на карте:"), plan.stops.len());
            if plan.outside > 0 {
                text += &format!(" ({} {})", plan.outside, tr("off it", "вне её"));
            }
            text += &format!(" · {} {} · {} {} · {} {}", tr("lines:", "линий:"), plan.lines.len(), tr("trips:", "рейсов:"), plan.patterns.len(), tr("departures:", "отправлений:"), plan.departures.len());
            ui.label(RichText::new(text).color(pal().text_strong));
            if plan.stops.is_empty() && !self.routes.is_empty() && !days.is_empty() {
                ui.label(RichText::new(tr("None of the chosen routes' stops on that day lie on the map", "Ни одна остановка выбранных маршрутов в этот день не лежит на карте")).small().color(pal().warn));
            }
            let can = !plan.stops.is_empty() && self.stop_type.is_some();
            if ui.add_enabled(can, egui::Button::new(icons::labelled(Icon::Construction, tr("Import", "Импортировать")))).clicked() {
                let opts = apply::Options { stop_object: self.stop_type.clone().unwrap_or_default(), at_road: self.at_road, lines: self.lines, masks: days.iter().map(|d| d.mask).collect(), turn: 2.0 };
                self.run = Some((plan.clone(), opts));
            }
            if let Some(r) = &self.report {
                ui.label(RichText::new(r).small().color(pal().text_dim));
            }
        });
        self.open = open;
    }

    /// The import asked for in the window, done (the app has the assets and the folders).
    pub fn apply_pending(&mut self, ed: &mut Editor, assets: Option<&mut Assets>, roots: Option<&Roots>) {
        let (Some(assets), Some(roots)) = (assets, roots) else { return };
        let Some((plan, opts)) = self.run.take() else { return };
        let r = apply::apply(ed, assets, vec![roots.content.clone(), roots.omsi.clone()], &roots.omsi, &plan, &opts);
        let text = r.text();
        log::info!("gtfs: {text}");
        ed.toast(text.clone());
        self.report = Some(text);
        // (the map's stops changed: what is on the map is worked out again)
        self.preview = None;
    }
}

/// Route numbers in the order people read them: 2 before 10, N1 after 99.
fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    let num = |s: &str| s.chars().take_while(|c| c.is_ascii_digit()).collect::<String>().parse::<u64>().ok();
    match (num(a), num(b)) {
        (Some(x), Some(y)) => x.cmp(&y).then_with(|| a.cmp(b)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => a.cmp(b),
    }
}
