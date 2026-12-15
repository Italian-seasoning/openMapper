//! The LiDAR windows: the import (files chosen, what they hold, where they go, then laid on
//! the map), the "LiDAR" row in a road's properties (what was measured there and the road
//! type that fits it best) and the list of every road whose type does not fit.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use egui::RichText;
use glam::DVec2;

use crate::doc::{tile_origin, tile_size, TileKey};
use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::library::Library;
use crate::lidar::{self, source, surface, terrain, Crs, Info, Placement, Surface};
use crate::lidar_fit::{self, Suggestion};
use crate::theme::pal;

/// Where the cloud goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// By its coordinates, when it and the map both say where they are.
    Auto,
    /// Its middle on the view's middle.
    View,
}

/// The import's choices.
#[derive(Debug, Clone, Copy)]
struct Opts {
    place: Place,
    /// Moved by this much after it is placed (m, east and north).
    shift: [f64; 2],
    blend: bool,
    blend_width: f64,
    ground_only: bool,
    /// Heights taken down to the map's (the base off), else as measured above the sea.
    relative: bool,
    /// Added to every height (m).
    raise: f32,
    /// The fine surface's cell (m).
    cell: f64,
}

impl Default for Opts {
    fn default() -> Self {
        Opts { place: Place::Auto, shift: [0.0, 0.0], blend: true, blend_width: 20.0, ground_only: true, relative: true, raise: 0.0, cell: 0.5 }
    }
}

/// What the background work sends back.
enum Msg {
    Scanned(Vec<Result<Info, String>>),
    Laid(Result<Laid, String>),
}

/// A gathered cloud, ready for the ground.
struct Laid {
    coarse: terrain::Coarse,
    merged: Arc<Surface>,
    saved: Option<String>,
    cells: usize,
}

struct Job {
    rx: mpsc::Receiver<Msg>,
    progress: Arc<AtomicU64>,
    total: u64,
    what: &'static str,
}

/// The LiDAR windows' state.
#[derive(Default)]
pub struct LidarUi {
    pub open: bool,
    pub suggest_open: bool,
    infos: Vec<Info>,
    errors: Vec<String>,
    job: Option<Job>,
    opts: Opts,
    /// The map folder's surface, as read (None: it has none).
    surface: Option<(PathBuf, Option<Arc<Surface>>)>,
    /// Each road's fit, with what it was worked out for.
    fits: HashMap<(TileKey, i64), (u64, Option<Suggestion>)>,
    /// The list of roads whose type does not fit, and the candidate chosen for each.
    rows: Vec<(Suggestion, usize)>,
    looked: bool,
}

/// A number that changes when a road's place or type does.
fn spline_stamp(sp: &omsi_map::MapSpline, s: &Arc<Surface>) -> u64 {
    let v = [sp.pos[0], sp.pos[1], sp.heading, sp.length, sp.radius, sp.mirror as u8 as f64, Arc::as_ptr(s) as usize as f64];
    let h = v.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, x| (h ^ x.to_bits()).wrapping_mul(0x100_0000_01b3));
    sp.file.bytes().fold(h, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3))
}

impl LidarUi {
    /// The map's surface (read from its folder the first time it is asked for).
    pub fn surface(&mut self, ed: &Editor) -> Option<Arc<Surface>> {
        let dir = &ed.doc.as_ref()?.dir;
        if self.surface.as_ref().is_none_or(|(d, _)| d != dir) {
            let p = surface::path_of(dir);
            let s = p.exists().then(|| Surface::load(&p)).and_then(|r| r.map_err(|e| log::warn!("LiDAR surface {}: {e}", p.display())).ok()).map(Arc::new);
            self.surface = Some((dir.clone(), s));
            self.fits.clear();
            self.rows.clear();
        }
        self.surface.as_ref().and_then(|(_, s)| s.clone())
    }

    /// The Terrain tool's LiDAR button.
    pub fn panel(&mut self, ui: &mut egui::Ui, ed: &mut Editor) {
        ui.add_space(8.0);
        ui.label(RichText::new("LiDAR").strong());
        ui.label(RichText::new(tr("A point cloud (LAS, LAZ, XYZ) or an elevation GeoTIFF laid on the map as its ground", "Облако точек (LAS, LAZ, XYZ) или GeoTIFF высот как рельеф карты")).small().color(pal().text_dim));
        ui.horizontal(|ui| {
            if ui.add_enabled(ed.doc.is_some(), egui::Button::new(icons::labelled(Icon::Import, tr("Import LiDAR…", "Импорт LiDAR…")))).clicked() {
                self.open = true;
                if self.infos.is_empty() {
                    self.choose();
                }
            }
            if self.surface(ed).is_some() && ui.button(icons::labelled(Icon::Road, tr("Road types…", "Типы дорог…"))).on_hover_text(tr("The roads whose type does not fit what the LiDAR measured", "Дороги, тип которых не совпадает с измеренным LiDAR")).clicked() {
                self.suggest_open = true;
            }
        });
    }

    fn choose(&mut self) {
        let Some(files) = rfd::FileDialog::new().add_filter("LiDAR", source::EXTENSIONS).set_title(tr("LiDAR point clouds or elevation rasters", "Облака точек LiDAR или растры высот")).pick_files() else { return };
        self.scan(files);
    }

    /// Look into files in the background.
    pub fn scan(&mut self, files: Vec<PathBuf>) {
        if files.is_empty() {
            return;
        }
        self.open = true;
        self.infos.clear();
        self.errors.clear();
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(AtomicU64::new(0));
        let total = files.len() as u64;
        let p = progress.clone();
        std::thread::spawn(move || {
            let out = files
                .iter()
                .map(|f| {
                    let r = source::scan(f).map_err(|e| format!("{}: {e:#}", f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
                    p.fetch_add(1, Ordering::Relaxed);
                    r
                })
                .collect();
            let _ = tx.send(Msg::Scanned(out));
        });
        self.job = Some(Job { rx, progress, total, what: tr("Reading the files…", "Чтение файлов…") });
    }

    /// The coordinate system all the files share (Unknown when they differ).
    fn common_crs(&self) -> Crs {
        let mut it = self.infos.iter().map(|i| i.crs);
        let Some(first) = it.next() else { return Crs::Unknown };
        if it.all(|c| c == first) { first } else { Crs::Unknown }
    }

    /// Where the cloud would go, and why.
    fn placement(&self, ed: &Editor, eye: Option<DVec2>) -> (Placement, String) {
        let crs = self.common_crs();
        let georef = ed.doc.as_ref().and_then(|d| crate::geo::GeoFile::load(&d.dir).georef(d.global.world_coordinates, tile_size()));
        let shift = DVec2::new(self.opts.shift[0], self.opts.shift[1]);
        if self.opts.place == Place::Auto && crs.lat_lon(DVec2::ZERO).is_some() {
            if let Some(georef) = georef {
                // (a shift by hand moves the map's point the cloud is put on)
                let place = Placement::Geo { crs, georef };
                if shift == DVec2::ZERO {
                    return (place, format!("{} ({})", tr("By its coordinates on the map's place on the Earth", "По координатам на месте карты на Земле"), crs.describe()));
                }
                let (lo, hi) = self.bounds();
                if let Some(w) = place.warp(lo, hi) {
                    let mid = (lo + hi) / 2.0;
                    return (Placement::At { from: mid, to: w.apply(mid) + shift }, tr("By its coordinates, moved by hand", "По координатам, сдвинуто вручную").into());
                }
            }
        }
        let why = if self.opts.place == Place::View {
            tr("Its middle on the view's middle", "Середина облака в центре вида")
        } else if crs.lat_lon(DVec2::ZERO).is_none() {
            tr("Its coordinate system is not known: its middle goes on the view's middle", "Система координат неизвестна: середина облака в центре вида")
        } else {
            tr("The map is not placed on the Earth (Real place): its middle goes on the view's middle", "Карта не привязана к Земле («Реальное место»): середина облака в центре вида")
        };
        let (lo, hi) = self.bounds();
        let to = eye.unwrap_or_else(|| ed.doc.as_ref().and_then(crate::heightmap::extent).map(|(a, b)| (tile_origin(a) + tile_origin((b.0 + 1, b.1 + 1))) / 2.0).unwrap_or(DVec2::ZERO));
        (Placement::At { from: (lo + hi) / 2.0, to: to + shift }, why.into())
    }

    /// The files' extent in their own coordinates.
    fn bounds(&self) -> (DVec2, DVec2) {
        let lo = self.infos.iter().fold(DVec2::splat(f64::MAX), |a, i| a.min(DVec2::new(i.min[0], i.min[1])));
        let hi = self.infos.iter().fold(DVec2::splat(f64::MIN), |a, i| a.max(DVec2::new(i.max[0], i.max[1])));
        (lo, hi)
    }

    /// Gather the clouds and lay them on the map (in the background; the ground is set when
    /// it is done).
    fn import(&mut self, ed: &mut Editor, eye: Option<DVec2>) {
        let Some(doc) = ed.doc.as_ref() else { return };
        let Some((a, b)) = crate::heightmap::extent(doc) else {
            ed.error(tr("The map has no tiles", "На карте нет тайлов"));
            return;
        };
        let clip = (tile_origin(a), tile_origin((b.0 + 1, b.1 + 1)));
        let (place, _) = self.placement(ed, eye);
        let infos = self.infos.clone();
        let o = self.opts;
        let dir = doc.dir.clone();
        let existing = self.surface(ed);
        // the base: the one the map's fetched terrain was made with, else the one an earlier
        // import used, else one under this cloud's ground
        let geo_base = crate::geo::GeoFile::load(&dir).terrain.base;
        let base = geo_base.or(existing.as_ref().map(|s| s.base));
        let (tx, rx) = mpsc::channel();
        let progress = Arc::new(AtomicU64::new(0));
        let total = infos.iter().map(|i| i.points).sum();
        let p = progress.clone();
        std::thread::spawn(move || {
            let run = || -> anyhow::Result<Laid> {
                let g = lidar::Gather { cell: o.cell, ground_only: o.ground_only, ..Default::default() };
                let mut new = lidar::gather(&infos, &place, clip, g, &p)?;
                if new.filled() == 0 {
                    anyhow::bail!("{}", tr("no ground points fell on the map's tiles", "ни одна точка земли не попала на тайлы карты"));
                }
                if o.relative {
                    let b = base.unwrap_or_else(|| lidar::natural_base(&new));
                    lidar::lower(&mut new, b);
                }
                let lay = terrain::Lay { blend: o.blend, blend_width: o.blend_width, offset: o.raise };
                let coarse = terrain::coarse(&new, &lay);
                let merged = match &existing {
                    Some(old) => old.merged(&new, lidar::Gather::default().max_cells),
                    None => new.clone(),
                };
                let saved = merged.save(&surface::path_of(&dir)).err().map(|e| e.to_string());
                Ok(Laid { coarse, cells: new.filled(), merged: Arc::new(merged), saved })
            };
            let _ = tx.send(Msg::Laid(run().map_err(|e| format!("{e:#}"))));
        });
        self.job = Some(Job { rx, progress, total, what: tr("Gathering the points…", "Сбор точек…") });
    }

    /// What came back from the background.
    fn poll(&mut self, ctx: &egui::Context, ed: &mut Editor) {
        let Some(job) = &self.job else { return };
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
        let msg = match job.rx.try_recv() {
            Ok(m) => m,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => {
                self.job = None;
                ed.error(tr("The LiDAR import stopped", "Импорт LiDAR прервался"));
                return;
            }
        };
        self.job = None;
        match msg {
            Msg::Scanned(list) => {
                for r in list {
                    match r {
                        Ok(i) => self.infos.push(i),
                        Err(e) => self.errors.push(e),
                    }
                }
                if !self.infos.iter().any(|i| i.classified()) {
                    self.opts.ground_only = false;
                } else {
                    self.opts.ground_only = true;
                }
            }
            Msg::Laid(Err(e)) => ed.error(format!("{}: {e}", tr("The LiDAR could not be imported", "Не удалось импортировать LiDAR"))),
            Msg::Laid(Ok(l)) => {
                let n = match ed.doc.as_mut() {
                    Some(doc) => terrain::apply(doc, &mut ed.history, &l.coarse),
                    None => 0,
                };
                if let Some(d) = ed.doc.as_ref() {
                    self.surface = Some((d.dir.clone(), Some(l.merged)));
                }
                self.fits.clear();
                self.rows.clear();
                if let Some(e) = l.saved {
                    ed.error(format!("{}: {e}", tr("The LiDAR surface could not be kept with the map", "Поверхность LiDAR не сохранилась с картой")));
                }
                if n == 0 {
                    ed.error(tr("The cloud covers none of the map's terrain", "Облако не покрывает рельеф карты"));
                } else {
                    ed.toast(format!("{} {n} {} ({} {})", tr("LiDAR laid on", "LiDAR наложен на"), tr("tiles", "тайлов"), l.cells, tr("cells of ground", "ячеек земли")));
                    self.open = false;
                }
            }
        }
    }

    /// The windows, each frame. `eye`: where the view is over the map.
    pub fn windows(&mut self, ctx: &egui::Context, ed: &mut Editor, lib: &Library, eye: Option<DVec2>) {
        self.poll(ctx, ed);
        if self.open && ed.doc.is_some() {
            let mut open = self.open;
            egui::Window::new(icons::labelled(Icon::Terrain, tr("Import LiDAR", "Импорт LiDAR")))
                .id(egui::Id::new("lidar import"))
                .open(&mut open)
                .default_pos([320.0, 90.0])
                .default_width(440.0)
                .resizable(true)
                .show(ctx, |ui| self.import_contents(ui, ed, eye));
            self.open = open && self.open;
        }
        if self.suggest_open && ed.doc.is_some() {
            let mut open = self.suggest_open;
            egui::Window::new(icons::labelled(Icon::Road, tr("Road types from LiDAR", "Типы дорог по LiDAR")))
                .id(egui::Id::new("lidar suggest"))
                .open(&mut open)
                .default_pos([340.0, 110.0])
                .default_size([620.0, 420.0])
                .resizable(true)
                .show(ctx, |ui| self.suggest_contents(ui, ed, lib));
            self.suggest_open = open;
        }
    }

    fn progress(&self, ui: &mut egui::Ui) -> bool {
        let Some(job) = &self.job else { return false };
        let done = job.progress.load(Ordering::Relaxed);
        let f = if job.total > 0 { (done as f32 / job.total as f32).min(1.0) } else { 0.0 };
        ui.label(job.what);
        ui.add(egui::ProgressBar::new(f).show_percentage());
        true
    }

    fn import_contents(&mut self, ui: &mut egui::Ui, ed: &mut Editor, eye: Option<DVec2>) {
        if self.progress(ui) {
            return;
        }
        ui.horizontal(|ui| {
            if ui.button(icons::labelled(Icon::Open, tr("Choose files…", "Выбрать файлы…"))).clicked() {
                self.choose();
            }
            ui.label(RichText::new("LAS · LAZ · XYZ/TXT/CSV · GeoTIFF").small().color(pal().text_dim));
        });
        for e in &self.errors {
            ui.label(RichText::new(e).small().color(pal().error));
        }
        if self.infos.is_empty() {
            ui.label(RichText::new(tr("Choose one or more files of one area. Classified clouds (ground = class 2) give the cleanest ground; LAZ is read as it is.", "Выберите один или несколько файлов одной местности. Классифицированные облака (земля = класс 2) дают самый чистый рельеф; LAZ читается как есть.")).small().color(pal().text_dim));
            return;
        }
        // what the files hold
        egui::Frame::new().fill(pal().field).inner_margin(6.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            for i in &self.infos {
                let name = i.path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                ui.label(RichText::new(format!("{name}  ({})", i.format.name())).strong());
                let size = DVec2::new(i.max[0] - i.min[0], i.max[1] - i.min[1]);
                let mut line = format!("{} {}", fmt_count(i.points), tr("points", "точек"));
                if i.crs.metric() {
                    line += &format!(", {:.0} × {:.0} m", size.x, size.y);
                    if let Some(c) = i.cell {
                        line += &format!(", {:.2} m {}", c, tr("a pixel", "на пиксель"));
                    } else if i.density() > 0.0 {
                        line += &format!(", {:.1} {}", i.density(), tr("points/m²", "точек/м²"));
                    }
                }
                line += &format!(", {} {:.1}…{:.1} m", tr("heights", "высоты"), i.min[2], i.max[2]);
                ui.label(RichText::new(line).small());
                let crs = match i.epsg {
                    Some(e) => format!("{} (EPSG:{e})", i.crs.describe()),
                    None => i.crs.describe(),
                };
                ui.label(RichText::new(format!("{}: {crs}", tr("Coordinates", "Координаты"))).small());
                let mut classes: Vec<&(u8, u64)> = i.classes.iter().collect();
                classes.sort_by(|a, b| b.1.cmp(&a.1));
                let total: u64 = classes.iter().map(|c| c.1).sum::<u64>().max(1);
                let list: Vec<String> = classes.iter().take(6).map(|(c, n)| format!("{} {:.0}%", lidar::class_name(*c), *n as f64 * 100.0 / total as f64)).collect();
                if !i.classified() {
                    ui.label(RichText::new(tr("No ground class: the lowest point of each cell is taken as the ground", "Нет класса «земля»: землёй считается нижняя точка каждой ячейки")).small().color(pal().warn));
                }
                ui.label(RichText::new(format!("{}: {}", tr("Classes", "Классы"), list.join(", "))).small().color(pal().text_dim));
            }
        });
        let (_, why) = self.placement(ed, eye);
        ui.add_space(4.0);
        egui::Grid::new("lidar opts").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            ui.label(tr("Placement", "Размещение"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.opts.place, Place::Auto, tr("By coordinates", "По координатам"));
                ui.selectable_value(&mut self.opts.place, Place::View, tr("At the view's middle", "В центре вида"));
            });
            ui.end_row();
            ui.label("");
            ui.label(RichText::new(why).small().color(pal().text_dim));
            ui.end_row();
            ui.label(tr("Move by", "Сдвиг"));
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut self.opts.shift[0]).speed(0.5).prefix(tr("east ", "восток ")).suffix(" m"));
                ui.add(egui::DragValue::new(&mut self.opts.shift[1]).speed(0.5).prefix(tr("north ", "север ")).suffix(" m"));
            });
            ui.end_row();
            ui.label(tr("Ground", "Рельеф"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.opts.blend, false, tr("Replace", "Заменить"));
                ui.selectable_value(&mut self.opts.blend, true, tr("Blend at the edges", "Сгладить края"));
                if self.opts.blend {
                    ui.add(egui::DragValue::new(&mut self.opts.blend_width).range(2.0..=200.0).speed(0.5).suffix(" m"));
                }
            });
            ui.end_row();
            ui.label(tr("Heights", "Высоты"));
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.opts.relative, true, tr("The map's (base taken off)", "Карты (без базы)"))
                    .on_hover_text(tr("The height the map's fetched terrain was lowered by (or an earlier LiDAR import's) is taken off, so the ground lies near 0 m", "Вычитается высота, на которую опущен загруженный рельеф карты (или прошлый импорт LiDAR): земля около 0 м"));
                ui.selectable_value(&mut self.opts.relative, false, tr("Above the sea", "Над уровнем моря"));
            });
            ui.end_row();
            ui.label(tr("Raise by", "Поднять на"));
            ui.add(egui::DragValue::new(&mut self.opts.raise).speed(0.1).suffix(" m"));
            ui.end_row();
            ui.label(tr("Detail", "Детали"));
            egui::ComboBox::from_id_salt("lidar cell").selected_text(format!("{:.2} m", self.opts.cell)).show_ui(ui, |ui| {
                for c in [0.25, 0.5, 1.0, 2.0] {
                    ui.selectable_value(&mut self.opts.cell, c, format!("{c:.2} m"));
                }
            });
            ui.end_row();
        });
        let classified = self.infos.iter().any(|i| i.classified());
        ui.add_enabled(classified, egui::Checkbox::new(&mut self.opts.ground_only, tr("Ground points only (class 2)", "Только точки земли (класс 2)")));
        ui.label(RichText::new(tr("Roads and objects keep their heights: best done before building. The fine surface is kept with the map for the road types' fit.", "Дороги и объекты остаются на своей высоте: лучше делать до строительства. Подробная поверхность хранится с картой для подбора типов дорог.")).small().color(pal().text_dim));
        ui.horizontal(|ui| {
            if ui.button(icons::labelled(Icon::Terrain, tr("Import", "Импортировать"))).clicked() {
                self.import(ed, eye);
            }
            if ui.button(tr("Clear", "Очистить")).clicked() {
                self.infos.clear();
                self.errors.clear();
            }
        });
    }

    /// The "LiDAR" row of a road's properties: what was measured and the type that fits.
    pub fn spline_row(&mut self, ui: &mut egui::Ui, ed: &mut Editor, lib: &Library, k: TileKey, id: i64) {
        let Some(s) = self.surface(ed) else { return };
        let Some(doc) = ed.doc.as_ref() else { return };
        let Some(sp) = doc.spline(k, id) else { return };
        let stamp = spline_stamp(sp, &s);
        if self.fits.get(&(k, id)).is_none_or(|(st, _)| *st != stamp) {
            let f = lidar_fit::suggest(doc, lib, &s, k, id);
            self.fits.insert((k, id), (stamp, f));
        }
        let Some((_, Some(f))) = self.fits.get(&(k, id)) else { return };
        let f = f.clone();
        let mut apply: Option<String> = None;
        ui.add_space(6.0);
        egui::Frame::new().fill(pal().field).inner_margin(6.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(RichText::new("LiDAR").strong());
                ui.label(RichText::new(format!("{} {}", tr("Measured:", "Измерено:"), f.measured.describe())).small());
            });
            if f.measured.kerbs < 0.3 {
                ui.label(RichText::new(tr("Few kerbs found: the edges are read from the asphalt", "Бордюров мало: края взяты по асфальту")).small().color(pal().text_dim));
            }
            let Some(best) = f.best.first() else { return };
            ui.horizontal_wrapped(|ui| {
                if f.mismatch() {
                    ui.label(RichText::new(format!("→ {} {}", tr("Recommended:", "Рекомендуется:"), best.name)).color(pal().accent));
                    if ui.small_button(icons::labelled(Icon::Swap, tr("Apply", "Применить"))).on_hover_text(type_hint(best)).clicked() {
                        apply = Some(best.rel.clone());
                    }
                } else {
                    ui.label(RichText::new(tr("The road's type fits", "Тип дороги подходит")).small().color(pal().ok));
                }
                ui.menu_button(tr("▾ other fits", "▾ другие варианты"), |ui| {
                    for c in &f.best {
                        let cur = c.rel.eq_ignore_ascii_case(&f.current);
                        let label = format!("{}{}  (±{:.1} m)", c.name, if cur { tr(" · now", " · сейчас") } else { "" }, c.score);
                        if ui.add_enabled(!cur, egui::Button::new(label)).on_hover_text(type_hint(c)).clicked() {
                            apply = Some(c.rel.clone());
                            ui.close();
                        }
                    }
                });
            });
        });
        if let (Some(rel), Some(doc)) = (apply, ed.doc.as_mut()) {
            lidar_fit::retype(doc, &mut ed.history, &[(k, id, rel)]);
        }
    }

    fn suggest_contents(&mut self, ui: &mut egui::Ui, ed: &mut Editor, lib: &Library) {
        let Some(s) = self.surface(ed) else {
            ui.label(tr("The map has no LiDAR yet: Terrain tool > Import LiDAR…", "На карте ещё нет LiDAR: инструмент «Рельеф» > Импорт LiDAR…"));
            return;
        };
        ui.horizontal(|ui| {
            if ui.button(icons::labelled(Icon::Search, tr("Look at every road", "Проверить все дороги"))).clicked() {
                if let Some(doc) = ed.doc.as_ref() {
                    self.rows = lidar_fit::suggest_all(doc, lib, &s).into_iter().filter(|x| x.mismatch()).map(|x| (x, 0)).collect();
                    self.looked = true;
                }
            }
            if !self.rows.is_empty() && ui.button(icons::labelled(Icon::DoneAll, tr("Apply all", "Применить все"))).clicked() {
                let changes: Vec<(TileKey, i64, String)> = self.rows.iter().filter_map(|(r, c)| r.best.get(*c).map(|b| (r.tile, r.id, b.rel.clone()))).collect();
                if let Some(doc) = ed.doc.as_mut() {
                    lidar_fit::retype(doc, &mut ed.history, &changes);
                    ed.toast(format!("{} {}", tr("Roads given another type:", "Дорог с другим типом:"), changes.len()));
                }
                self.rows.clear();
                self.fits.clear();
            }
        });
        ui.label(RichText::new(tr("Each road read across every 3 m: kerbs, the asphalt's width and the footways, compared with the road types of the catalogue", "Каждая дорога через каждые 3 м: бордюры, ширина асфальта и тротуары, сравниваются с типами дорог каталога")).small().color(pal().text_dim));
        if self.looked && self.rows.is_empty() {
            ui.label(RichText::new(tr("Every road the LiDAR covers has a type that fits", "У всех дорог, покрытых LiDAR, подходящий тип")).color(pal().ok));
            return;
        }
        let mut apply: Option<usize> = None;
        let mut focus: Option<(TileKey, i64)> = None;
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new("lidar rows").num_columns(4).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
                ui.label(RichText::new(tr("Road", "Дорога")).strong());
                ui.label(RichText::new(tr("Measured", "Измерено")).strong());
                ui.label(RichText::new(tr("Recommended", "Рекомендуется")).strong());
                ui.label("");
                ui.end_row();
                for (i, (r, chosen)) in self.rows.iter_mut().enumerate() {
                    let now = lib.find(&r.current).map(|a| a.name.clone()).unwrap_or_else(|| r.current.clone());
                    if ui.link(format!("#{}  {now}", r.id)).on_hover_text(tr("Select it", "Выбрать её")).clicked() {
                        focus = Some((r.tile, r.id));
                    }
                    ui.label(RichText::new(r.measured.describe()).small());
                    let sel = r.best.get(*chosen).map(|c| c.name.clone()).unwrap_or_default();
                    egui::ComboBox::from_id_salt(("lidar pick", r.tile, r.id)).selected_text(sel).width(170.0).show_ui(ui, |ui| {
                        for (j, c) in r.best.iter().enumerate() {
                            ui.selectable_value(chosen, j, format!("{}  (±{:.1} m)", c.name, c.score)).on_hover_text(type_hint(c));
                        }
                    });
                    if ui.small_button(tr("Apply", "Применить")).clicked() {
                        apply = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(i) = apply {
            let (r, c) = self.rows.remove(i);
            if let (Some(b), Some(doc)) = (r.best.get(c), ed.doc.as_mut()) {
                lidar_fit::retype(doc, &mut ed.history, &[(r.tile, r.id, b.rel.clone())]);
            }
            self.fits.remove(&(r.tile, r.id));
        }
        if let Some((k, id)) = focus {
            ed.selected = Some(crate::doc::Sel::Spline(k, id));
            if let Some(sp) = ed.doc.as_ref().and_then(|d| d.spline(k, id)) {
                let c = omsi_geometry::SplineCurve::from_map(sp, tile_origin(k));
                let m = c.point_at(c.length / 2.0);
                ed.look_request = Some(DVec2::new(m.x, m.y));
            }
        }
    }
}

/// What a candidate type measures.
fn type_hint(c: &lidar_fit::Candidate) -> String {
    let p = &c.profile;
    format!("{}\n{} {:.1} m, {} {}, {} {:.1} / {:.1} m", c.rel, tr("roadway", "проезжая часть"), p.roadway, p.lanes, tr("lanes", "полос"), tr("footways", "тротуары"), p.foot_left, p.foot_right)
}

fn fmt_count(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1} M", n as f64 / 1e6)
    } else if n >= 10_000 {
        format!("{:.0} k", n as f64 / 1e3)
    } else {
        n.to_string()
    }
}
