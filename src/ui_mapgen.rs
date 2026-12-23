//! Map generator (Map menu): one window. The data (OpenStreetMap for the map's place, or a file;
//! the map's LiDAR surface when there is one), what to make, then a plan worked out in the
//! background and shown before anything is put on the map; Generate lays it as one undo step.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use glam::DVec2;

use crate::doc::{tile_origin, tile_size};
use crate::editor::Editor;
use crate::geo::Georef;
use crate::i18n::tr;
use crate::lidar::surface::{self, Surface};
use crate::mapgen::{self, catalogue, osm::OsmData, Options, Plan, Progress};

/// A plan worked out, with the surface it was made with.
pub struct Ready {
    pub plan: Plan,
    pub opt: Options,
    pub lidar: Option<Arc<Surface>>,
}

#[derive(Default)]
pub struct MapgenUi {
    /// The section is on screen (the catalogue is read only then).
    shown: bool,
    /// Asked for: the hand-made OSM import (roads by type, bus lines).
    pub manual: bool,
    opt: Options,
    osm: Option<Arc<OsmData>>,
    /// Where the data came from (shown).
    source: String,
    download: Option<Receiver<Result<OsmData, String>>>,
    reader: catalogue::Reader,
    cat_ready: bool,
    job: Option<(Arc<Progress>, Receiver<Ready>)>,
    ready: Option<Ready>,
    status: Option<(String, bool)>,
    /// Asked for: lay the plan (the app has the assets).
    pub go: Option<Ready>,
    pub cat: Option<catalogue::Catalogue>,
}

/// The map's tiles' box (world).
fn map_box(ed: &Editor) -> Option<(DVec2, DVec2)> {
    let doc = ed.doc.as_ref()?;
    let b = doc.tiles.keys().fold((DVec2::splat(f64::MAX), DVec2::splat(f64::MIN)), |(a, b), k| (a.min(tile_origin(*k)), b.max(tile_origin(*k) + DVec2::splat(tile_size()))));
    (b.0.x < b.1.x).then_some(b)
}

impl MapgenUi {
    /// Each frame: the download and the plan polled, the catalogue read while the section is
    /// shown (the models load on the assets' threads).
    pub fn tick(&mut self, ctx: &egui::Context, lib: &crate::library::Library, roots: Option<&crate::install::Roots>, assets: Option<&mut crate::assets::Assets>) {
        self.poll(ctx);
        let shown = std::mem::take(&mut self.shown);
        if !shown {
            return;
        }
        if let (Some(r), Some(a)) = (roots, assets) {
            if !self.reader.started() {
                self.reader.start(lib, &r.omsi);
            }
            if !self.cat_ready && self.reader.poll(a) {
                self.cat_ready = true;
            }
            if !self.cat_ready {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }

    /// The generator's section (in the Satellite, terrain and OSM window).
    pub fn contents(&mut self, ui: &mut egui::Ui, ed: &Editor, georef: Option<Georef>) {
        self.shown = true;
        let ctx = ui.ctx().clone();
        let ctx = &ctx;
        {
            let Some(doc) = ed.doc.as_ref() else { return };
            ui.label(tr(
                "Reads OpenStreetMap (and LiDAR, when the map has it) the way a mapper would: two one-way roads side by side are one divided road, lanes and widths from tags or the scan, building heights from tags or LiDAR, trees where the scan sees crowns.",
                "Читает OpenStreetMap (и LiDAR, если он есть у карты) как маппер: две односторонние дороги рядом — одна дорога с разделителем, полосы и ширина по тегам или скану, высота домов по тегам или LiDAR, деревья там, где скан видит кроны.",
            ));
            ui.separator();
            // 1. the data
            ui.strong(tr("Data", "Данные"));
            ui.horizontal(|ui| {
                let busy = self.download.is_some();
                let can = georef.is_some() && !busy;
                if ui.add_enabled(can, egui::Button::new(tr("Download OSM for the map's area", "Скачать OSM для области карты"))).on_disabled_hover_text(tr("Find the map's place above first", "Сначала найдите место карты выше")).clicked() {
                    if let Some(bbox) = georef.as_ref().and_then(|g| crate::ui_osm::bbox(ed, g)) {
                        let (tx, rx) = channel();
                        let q = mapgen::osm::query(bbox);
                        let c = ctx.clone();
                        std::thread::spawn(move || {
                            let r = crate::geo::fetch::overpass(&q).map_err(|e| e.to_string()).and_then(|b| mapgen::osm::parse_json(&b));
                            let _ = tx.send(r);
                            c.request_repaint();
                        });
                        self.download = Some(rx);
                        self.status = Some((tr("Downloading…", "Скачивание…").into(), false));
                    }
                }
                if busy {
                    ui.spinner();
                }
                if ui.button(tr("Open a file (.osm, .json)…", "Открыть файл (.osm, .json)…")).clicked() {
                    if let Some(p) = rfd::FileDialog::new().add_filter("OpenStreetMap", &["osm", "xml", "json"]).pick_file() {
                        self.load_file(p);
                    }
                }
            });
            if let Some(o) = &self.osm {
                ui.label(format!("{} · {} {}, {} {}, {} {}", self.source, o.ways.len(), tr("ways", "линий"), o.areas.len(), tr("areas", "областей"), o.points.len(), tr("points", "точек")));
            }
            let lidar = surface::path_of(&doc.dir);
            if lidar.exists() {
                ui.label(format!("LiDAR: {}", tr("the map's surface is used (heights of ground, buildings and trees)", "используется поверхность карты (высоты земли, домов и деревьев)")));
            } else {
                ui.weak(tr("LiDAR: none for this map (Map → LiDAR… imports it); OSM alone is used", "LiDAR: у карты нет (Карта → LiDAR… импортирует); используется только OSM"));
            }
            if !self.cat_ready {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("{} {}/{}", tr("Reading the installation's models", "Читаю модели установки"), self.reader.total - self.reader.left(), self.reader.total));
                });
            } else {
                let c = &self.reader.cat;
                let lamp = c.props.iter().any(|(k, _)| *k == mapgen::furniture::Prop::Lamp);
                ui.weak(format!(
                    "{} {} · {} {} · {} {} · {} {} · {}",
                    c.buildings.len(),
                    tr("building models", "моделей зданий"),
                    c.trees.len(),
                    tr("tree models", "моделей деревьев"),
                    c.props.len(),
                    tr("street furniture models", "моделей уличной мебели"),
                    c.grounds.len(),
                    tr("ground textures", "текстур земли"),
                    if c.asphalt.is_some() { tr("asphalt found", "асфальт найден") } else { tr("no asphalt texture", "нет текстуры асфальта") }
                ))
                .on_hover_text(if lamp { tr("A street lamp model was found", "Найдена модель фонаря") } else { tr("No street lamp model: openMapper's own lamp is made", "Модели фонаря нет: будет сделан свой фонарь openMapper") });
            }
            ui.separator();
            // 2. what to make, grouped by what a mapper thinks of
            ui.strong(tr("What to make", "Что строить"));
            let has_lidar = lidar.exists();
            let lines: Vec<String> = self.osm.as_ref().map(|d| d.line_numbers()).unwrap_or_default();
            let o = &mut self.opt;
            let before = format!("{o:?}");
            egui::Grid::new("mapgen what").num_columns(2).spacing([18.0, 6.0]).striped(false).show(ui, |ui| {
                // roads
                ui.label(egui::RichText::new(tr("Roads", "Дороги")).strong());
                ui.vertical(|ui| {
                    ui.checkbox(&mut o.roads, tr("Roads and junctions", "Дороги и перекрёстки"));
                    ui.add_enabled_ui(o.roads, |ui| {
                        // which roads: by their kind, or the ones the buses run on
                        ui.horizontal(|ui| {
                            ui.radio_value(&mut o.bus_routes, false, tr("By kind", "По видам"));
                            ui.radio_value(&mut o.bus_routes, true, tr("Only where buses run", "Только где ходят автобусы")).on_hover_text(tr(
                                "The roads OSM's bus and trolleybus lines run along, with the roundabouts on their way; side streets are left out",
                                "Дороги, по которым идут автобусные и троллейбусные маршруты OSM, с кольцами на их пути; боковые улицы не строятся",
                            ));
                        });
                        if o.bus_routes {
                            if lines.is_empty() {
                                ui.weak(tr("The data has no bus lines: download OSM again (older downloads and files without relations hold none)", "В данных нет автобусных маршрутов: скачайте OSM заново (в старых загрузках и файлах без отношений их нет)"));
                            } else {
                                let shown = if o.bus_lines.is_empty() { tr("every line", "все маршруты").to_string() } else { o.bus_lines.join(", ") };
                                egui::CollapsingHeader::new(format!("{} {} ({shown})", lines.len(), tr("lines", "маршрутов"))).id_salt("mapgen lines").show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui.small_button(tr("All", "Все")).clicked() {
                                            o.bus_lines.clear();
                                        }
                                        ui.weak(tr("None ticked: every line", "Ничего не отмечено — все маршруты"));
                                    });
                                    egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            for l in &lines {
                                                let mut on = o.bus_lines.iter().any(|x| x == l);
                                                if ui.checkbox(&mut on, l).changed() {
                                                    if on {
                                                        o.bus_lines.push(l.clone());
                                                    } else {
                                                        o.bus_lines.retain(|x| x != l);
                                                    }
                                                }
                                            }
                                        });
                                    });
                                });
                            }
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(&mut o.main_roads, tr("Main", "Главные")).on_hover_text(tr("Motorways, trunk, primary and secondary roads", "Магистрали, первичные и вторичные дороги"));
                                ui.checkbox(&mut o.minor_roads, tr("Tertiary", "Третичные")).on_hover_text(tr("Tertiary and unclassified roads", "Третичные и неклассифицированные дороги"));
                                ui.checkbox(&mut o.residential, tr("Residential", "Жилые улицы")).on_hover_text(tr("Residential and living streets", "Жилые улицы и жилые зоны"));
                                ui.checkbox(&mut o.service_roads, tr("Service", "Служебные")).on_hover_text(tr("Yards, car parks' ways in, depots", "Дворы, въезды на парковки, депо"));
                            });
                        }
                        ui.checkbox(&mut o.paths, tr("Footpaths and cycleways", "Пешеходные и велодорожки"));
                        ui.checkbox(&mut o.crossings, tr("Zebra crossings", "Пешеходные переходы"));
                        ui.checkbox(&mut o.tracks, tr("Railways and tram tracks", "Железные дороги и трамвайные пути")).on_hover_text(tr("Laid as single splines, without switches or junctions: a start to finish by hand", "Кладутся отдельными сплайнами, без стрелок и узлов: заготовка для ручной доводки"));
                    });
                });
                ui.end_row();
                // the street
                ui.label(egui::RichText::new(tr("Street", "Улица")).strong());
                ui.vertical(|ui| {
                    ui.checkbox(&mut o.lamps, tr("Street lamps", "Фонари")).on_hover_text(tr("Along every street at its kerb, both sides of wide and divided ones; OSM's own lamps where a street has them. Without a lamp model in the installation, openMapper's own lamp that lights up at night", "Вдоль каждой улицы у бордюра, на широких и разделённых — с обеих сторон; где в OSM есть свои фонари — по ним. Если в установке нет модели фонаря, ставится свой фонарь openMapper, который светит ночью"));
                    ui.checkbox(&mut o.furniture, tr("Benches, bins, hydrants, bollards, post boxes", "Скамейки, урны, гидранты, столбики, почтовые ящики")).on_hover_text(tr("Where OSM has them, turned to the street; each with a fitting model of the installation", "Там, где они есть в OSM, повёрнутые к улице; для каждого — подходящая модель установки"));
                    ui.checkbox(&mut o.barriers, tr("Fences and walls", "Заборы и стены")).on_hover_text(tr("Where OSM draws them, with the installation's fence and wall splines; cut where they would cross a road", "Там, где они нарисованы в OSM, сплайнами заборов и стен из установки; обрезаются там, где пересекли бы дорогу"));
                    ui.checkbox(&mut o.stops, tr("Bus and tram stops", "Автобусные и трамвайные остановки"));
                });
                ui.end_row();
                // buildings
                ui.label(egui::RichText::new(tr("Buildings", "Здания")).strong());
                ui.vertical(|ui| {
                    ui.checkbox(&mut o.buildings, tr("Buildings from OSM footprints (with their parts)", "Здания по контурам OSM (с частями)"));
                    ui.add_enabled_ui(o.buildings, |ui| {
                        let mut installed = o.model_fit > 0.0;
                        if ui.checkbox(&mut installed, format!("OMSI · {}", tr("library models where they fit", "модели библиотеки, где подходят"))).changed() {
                            o.model_fit = if installed { 0.55 } else { 0.0 };
                            if !installed { o.make_buildings = true; }
                        }
                        if installed {
                            ui.add(egui::Slider::new(&mut o.model_fit, 0.05..=1.0)).on_hover_text(tr("0: every building made from its footprint. Higher: a model of the installation is put where its size fits the footprint this well", "0 — все здания строятся по контурам. Больше — где модель установки подходит по размеру настолько, ставится она"));
                            ui.checkbox(&mut o.make_buildings, tr("Make 3D buildings (heights, roof shapes)", "Строить 3D-здания (высоты, формы крыш)"));
                        } else {
                            o.make_buildings = true;
                        }
                    });
                });
                ui.end_row();
                // nature
                ui.label(egui::RichText::new(tr("Nature", "Природа")).strong());
                ui.vertical(|ui| {
                    ui.checkbox(&mut o.vegetation, tr("Woods, parks, tree rows, hedges", "Леса, парки, ряды деревьев, живые изгороди"));
                    ui.add_enabled(o.vegetation, egui::Slider::new(&mut o.forest_density, 50.0..=1200.0).text(tr("trees a hectare in woods", "деревьев на гектар в лесу"))).on_hover_text(tr("Where LiDAR does not show the crowns themselves", "Там, где LiDAR не показывает сами кроны"));
                    ui.checkbox(&mut o.street_trees, tr("Trees along residential streets", "Деревья вдоль жилых улиц")).on_hover_text(tr("In the verge behind the sidewalk, where there is room before the houses", "На газоне за тротуаром, где до домов есть место"));
                    ui.checkbox(&mut o.ground, tr("Paint the ground by land use", "Красить землю по землепользованию")).on_hover_text(tr("Grass in parks and lawns, forest floor in woods, fields, sand, gravel by railways: with the installation's ground textures, each on its own layer", "Трава в парках и на газонах, лесная подстилка в лесах, поля, песок, щебень у путей — текстурами земли из установки, каждая на своём слое"));
                    ui.checkbox(&mut o.water, tr("Water", "Вода"));
                });
                ui.end_row();
                // the ground
                ui.label(egui::RichText::new(tr("Terrain", "Рельеф")).strong());
                ui.add_enabled(has_lidar, egui::Checkbox::new(&mut o.terrain, tr("Ground from LiDAR", "Рельеф по LiDAR"))).on_disabled_hover_text(tr("The map has no LiDAR surface (Map → LiDAR…)", "У карты нет поверхности LiDAR (Карта → LiDAR…)"));
                ui.end_row();
            });
            ui.collapsing(tr("More", "Ещё"), |ui| {
                ui.checkbox(&mut o.left_hand, tr("Left-hand traffic", "Левостороннее движение"));
                ui.add(egui::DragValue::new(&mut o.seed).prefix(tr("Variation ", "Вариант "))).on_hover_text(tr("The same variation gives the same map every time; another one picks other models and turns", "Один и тот же вариант даёт одну и ту же карту; другой — другие модели и повороты"));
            });
            if format!("{:?}", self.opt) != before {
                // (what is shown is made with what is ticked)
                self.ready = None;
            }
            ui.separator();
            // 3. the plan
            ui.strong(tr("Plan, then generate", "План, потом генерация"));
            if let Some((p, _)) = &self.job {
                let done = p.permille.load(Ordering::Relaxed) as f32 / 1000.0;
                let step = p.step.lock().map(|s| s.clone()).unwrap_or_default();
                ui.add(egui::ProgressBar::new(done).text(step).show_percentage());
                if ui.button(tr("Cancel", "Отмена")).clicked() {
                    p.cancel.store(true, Ordering::Relaxed);
                }
            } else {
                let can = self.osm.is_some() && self.cat_ready;
                if ui.add_enabled(can, egui::Button::new(tr("Work out the plan", "Составить план"))).clicked() {
                    if let (Some(g), Some(clip)) = (georef.clone(), map_box(ed)) {
                        self.start(ctx, g, clip, doc.dir.clone());
                    }
                }
            }
            if let Some(r) = &self.ready {
                plan_table(ui, &r.plan);
                if !r.plan.notes.is_empty() {
                    egui::CollapsingHeader::new(format!("{} ({})", tr("How it was read", "Как это прочитано"), r.plan.notes.len())).show(ui, |ui| {
                        egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                            for n in &r.plan.notes {
                                ui.label(n);
                            }
                        });
                    });
                }
                if ui.button(egui::RichText::new(tr("Generate (one undo step)", "Сгенерировать (один шаг отмены)")).strong()).clicked() {
                    self.go = self.ready.take();
                    self.cat = Some(self.reader.cat.clone());
                }
            }
            if let Some((s, bad)) = &self.status {
                if *bad {
                    ui.colored_label(egui::Color32::from_rgb(220, 90, 80), s);
                } else {
                    ui.weak(s);
                }
            }
            if ui.small_button(tr("Import roads by hand instead (types per road class, bus lines)…", "Импорт дорог вручную (типы по классам дорог, автобусные линии)…")).clicked() {
                self.manual = true;
            }
        }
    }

    fn load_file(&mut self, p: PathBuf) {
        match mapgen::osm::parse_file(&p) {
            Ok(d) => {
                self.source = p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
                self.osm = Some(Arc::new(d));
                self.ready = None;
                self.status = None;
            }
            Err(e) => self.status = Some((e, true)),
        }
    }

    /// The download and the plan, when they come.
    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.download {
            if let Ok(r) = rx.try_recv() {
                self.download = None;
                match r {
                    Ok(d) => {
                        self.source = "OpenStreetMap".into();
                        self.osm = Some(Arc::new(d));
                        self.ready = None;
                        self.status = None;
                    }
                    Err(e) => self.status = Some((format!("{} {e}", tr("Download failed:", "Скачать не удалось:")), true)),
                }
            }
        }
        if let Some((p, rx)) = &self.job {
            match rx.try_recv() {
                Ok(r) => {
                    let cancelled = p.cancelled();
                    self.job = None;
                    if cancelled {
                        self.status = Some((tr("Cancelled", "Отменено").into(), false));
                    } else {
                        self.status = None;
                        self.ready = Some(r);
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.job = None;
                    self.status = Some((tr("The plan could not be made (see the log)", "План составить не удалось (см. журнал)").into(), true));
                }
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
    }

    fn start(&mut self, ctx: &egui::Context, georef: Georef, clip: (DVec2, DVec2), dir: PathBuf) {
        let Some(osm) = self.osm.clone() else { return };
        let progress = Arc::new(Progress::default());
        let (tx, rx) = channel();
        let (opt, cat, p, c) = (self.opt.clone(), self.reader.cat.clone(), progress.clone(), ctx.clone());
        std::thread::spawn(move || {
            p.set(10, tr("LiDAR", "LiDAR"));
            let path = surface::path_of(&dir);
            let lidar = path.exists().then(|| Surface::load(&path)).and_then(|r| r.map_err(|e| log::warn!("LiDAR surface {}: {e}", path.display())).ok()).map(Arc::new);
            let ev = mapgen::Evidence { osm: (*osm).clone(), georef, clip, lidar: lidar.clone() };
            let plan = mapgen::interpret(&ev, &opt, &cat, &p);
            let _ = tx.send(Ready { plan, lidar, opt });
            c.request_repaint();
        });
        self.job = Some((progress, rx));
        self.ready = None;
        self.status = None;
    }
}

/// The plan, a row for each kind of thing in it.
fn plan_table(ui: &mut egui::Ui, plan: &Plan) {
    let (streets, divided) = plan.roads.as_ref().map(|r| r.counts()).unwrap_or((0, 0));
    let made = plan.buildings.iter().filter(|b| b.model.is_none()).count();
    let mut rows: Vec<(&str, String)> = vec![
        (tr("Roads", "Дороги"), format!("{streets} ({divided} {})", tr("divided", "с разделителем"))),
        (tr("Crossings", "Переходы"), plan.roads.as_ref().map(|r| r.crossings()).unwrap_or(0).to_string()),
        (tr("Buildings", "Здания"), format!("{} ({made} {})", plan.buildings.len(), tr("made", "строится"))),
        (tr("Trees", "Деревья"), plan.trees.len().to_string()),
    ];
    for k in mapgen::furniture::Prop::ALL {
        let n = plan.props.iter().filter(|p| p.kind == k).count();
        if n > 0 {
            rows.push((k.label(), n.to_string()));
        }
    }
    if !plan.ground.is_empty() {
        let kinds: Vec<&str> = mapgen::ground::Ground::ALL.iter().filter(|g| plan.ground.iter().any(|a| a.kind == **g)).map(|g| g.label()).collect();
        rows.push((tr("Ground", "Земля"), format!("{} ({})", plan.ground.len(), kinds.join(", "))));
    }
    if !plan.barriers.is_empty() {
        rows.push((tr("Fences and walls", "Заборы и стены"), plan.barriers.len().to_string()));
    }
    rows.push((tr("Water", "Вода"), plan.water.len().to_string()));
    rows.push((tr("Stops", "Остановки"), plan.stops.len().to_string()));
    egui::Grid::new("mapgen plan").num_columns(2).spacing([18.0, 2.0]).striped(true).show(ui, |ui| {
        for (k, v) in rows {
            ui.label(egui::RichText::new(k).color(crate::theme::pal().text_dim));
            ui.label(v);
            ui.end_row();
        }
    });
}
