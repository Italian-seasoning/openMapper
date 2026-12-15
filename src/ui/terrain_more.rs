//! The Terrain panel's settings of its newer modes: the slope limit, the stamp, embankment
//! sides, picking a height for Flatten, and objects to ground.

use super::*;
use crate::terrain_shape::StampShape;

/// What a mode does, under the mouse in the list of modes (the newer ones).
pub(super) fn mode_help(m: TerrainMode) -> Option<&'static str> {
    Some(match m {
        TerrainMode::SlopeLimit => tr("Drag the brush: ground steeper than the slope set settles to it, its top coming down as its foot fills up, as loose earth does. Hold longer for more", "Проведите кистью: земля круче заданного уклона оседает до него, верх опускается, низ заполняется, как у рыхлой земли. Держите дольше: сильнее"),
        TerrainMode::Stamp => tr("Click to press a shape into the ground as wide as the brush: a hill, a plateau, a crater or a grey picture. Each click is one undo step", "Щелчок вдавливает в землю фигуру шириной с кисть: холм, плато, кратер или серую картинку. Каждый щелчок: один шаг отмены"),
        TerrainMode::FromObjects => tr("Turn objects into ground: click them (Shift adds more) or select them with the Select tool. The ground takes the shape of their top and is painted with a ground layer under them; the objects can go", "Превратить объекты в землю: щёлкните их (Shift добавляет) или выделите инструментом выбора. Земля принимает форму их верха и красится слоем земли под ними; объекты можно убрать"),
        _ => return None,
    })
}

/// A slope in degrees, with the same as a rise over a run ("1 : 1.5").
fn ratio(deg: f32) -> String {
    let t = (deg as f64).to_radians().tan();
    if t <= 1e-3 {
        return String::new();
    }
    format!("1 : {:.2}", 1.0 / t).trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The settings of the mode chosen (only the newer modes and options have any here).
pub(super) fn options(ui: &mut egui::Ui, st: &mut UiState, ed: &mut Editor, actions: &mut Vec<Action>) {
    match ed.terrain_mode {
        TerrainMode::SlopeLimit => {
            ui.horizontal(|ui| {
                ui.label(tr("Steepest slope", "Наибольший уклон"));
                let r = ui.add(egui::DragValue::new(&mut ed.terrain_x.slope_max).speed(0.5).range(2.0..=80.0).fixed_decimals(0).suffix("°"));
                help(st, &r, tr("The steepest the ground under the brush may stand; steeper ground settles to this. 30° is loose earth, 45° firm ground, 15° a gentle bank", "Самый крутой уклон земли под кистью; более крутая земля оседает до него. 30°: рыхлая земля, 45°: плотный грунт, 15°: пологий откос"));
                ui.label(RichText::new(ratio(ed.terrain_x.slope_max)).small().color(pal().text_dim));
            });
        }
        TerrainMode::Stamp => stamp_options(ui, st, ed),
        TerrainMode::Ramp | TerrainMode::AlongSpline => {
            ui.horizontal(|ui| {
                let r = check(ui, &mut ed.terrain_x.embank, tr("Embankment sides", "Откосы насыпи"));
                help(st, &r, tr("On: the bed is level across, and its sides go down (a fill) or up (a cutting) at the slope set until they meet the ground, however far that is. Off: the ground eases back over the brush's rim", "Включено: полотно ровное поперёк, а откосы идут вниз (насыпь) или вверх (выемка) с заданным уклоном до встречи с землёй, как бы далеко это ни было. Выключено: земля плавно возвращается у края кисти"));
                if ed.terrain_x.embank {
                    let r = ui.add(egui::DragValue::new(&mut ed.terrain_x.embank_slope).speed(0.5).range(5.0..=75.0).fixed_decimals(1).suffix("°"));
                    help(st, &r, tr("The sides' slope: 33.7° is the usual 1 : 1.5 of a road's fill, 26.6° is 1 : 2", "Уклон откосов: 33,7° (обычные 1 : 1,5 у дорожной насыпи), 26,6° (1 : 2)"));
                    ui.label(RichText::new(ratio(ed.terrain_x.embank_slope)).small().color(pal().text_dim));
                }
            });
        }
        TerrainMode::Flatten => {
            let picking = ed.terrain_x.picking_height;
            let r = ui.add(egui::Button::new(icons::labelled(Icon::Dropper, tr("Pick a height", "Взять высоту"))).selected(picking));
            help(st, &r, tr("Click this, then the ground in the view: Flatten levels to the height there (Esc calls it off)", "Нажмите, затем щёлкните землю в виде: «Выровнять» будет выравнивать до высоты там (Esc отменяет)"));
            if r.clicked() {
                ed.terrain_x.picking_height = !picking;
            }
            if picking {
                ui.label(RichText::new(tr("Click the ground whose height to take", "Щёлкните землю, высоту которой взять")).small().color(pal().accent));
            }
        }
        TerrainMode::FromObjects => to_ground_options(ui, st, ed, actions),
        _ => {}
    }
}

fn stamp_options(ui: &mut egui::Ui, st: &mut UiState, ed: &mut Editor) {
    ui.horizontal_wrapped(|ui| {
        for s in StampShape::ALL {
            let r = ui.add(egui::Button::new(icons::labelled(s.icon(), s.label())).selected(ed.terrain_x.stamp == s));
            help(st, &r, s.help());
            if r.clicked() {
                ed.terrain_x.stamp = s;
            }
        }
    });
    egui::Grid::new("stamp").num_columns(2).spacing(Vec2::new(8.0, 6.0)).show(ui, |ui| {
        ui.label(tr("Height", "Высота"));
        let r = ui.add(egui::DragValue::new(&mut ed.terrain_x.stamp_height).speed(0.1).range(-100.0..=100.0).fixed_decimals(1).suffix(" m"));
        help(st, &r, tr("How high the stamp raises the ground at its fullest (below zero it digs). A plateau's top is this much over the ground at its middle; a crater is dug this deep", "Насколько штамп поднимает землю в самом высоком месте (ниже нуля: копает). Верх плато: на столько выше земли в середине; кратер копается на эту глубину"));
        ui.end_row();
        if ed.terrain_x.stamp == StampShape::Picture {
            ui.label(tr("Picture", "Картинка"));
            ui.horizontal(|ui| {
                let r = ui.add(egui::Button::new(icons::labelled(Icon::Image, tr("Choose…", "Выбрать…"))));
                help(st, &r, tr("A grey picture (PNG, TIFF, BMP, JPEG): white is the full height, black none; a 16-bit one gives the smoothest ground", "Серая картинка (PNG, TIFF, BMP, JPEG): белое на полную высоту, чёрное без изменений; 16-битная даёт самый гладкий рельеф"));
                if r.clicked() {
                    choose_picture(ed);
                }
                let name = ed.terrain_x.stamp_picture.as_ref().and_then(|(p, _)| p.file_name()).map(|n| n.to_string_lossy().to_string());
                ui.label(RichText::new(name.unwrap_or_else(|| tr("none", "нет").into())).small().color(pal().text_dim));
            });
            ui.end_row();
            ui.label(tr("Turn", "Поворот"));
            let r = ui.add(egui::DragValue::new(&mut ed.terrain_x.stamp_turn).speed(1.0).range(-360.0..=360.0).fixed_decimals(0).suffix("°"));
            help(st, &r, tr("The picture turned anticlockwise; the square it fills is drawn on the ground", "Поворот картинки против часовой стрелки; квадрат, который она занимает, показан на земле"));
            ui.end_row();
        }
    });
    ui.label(RichText::new(tr("The line over the ground shows the shape the next click leaves.", "Линия над землёй показывает форму, которую оставит следующий щелчок.")).small().color(pal().text_dim));
}

fn choose_picture(ed: &mut Editor) {
    let Some(path) = rfd::FileDialog::new().add_filter(tr("Pictures", "Картинки"), &["png", "tif", "tiff", "bmp", "jpg", "jpeg"]).set_title(tr("A picture for the stamp", "Картинка для штампа")).pick_file() else { return };
    match crate::heightmap::Picture::load(&path) {
        Ok(mut pic) => {
            // (an 8-bit picture steps: a little smoothing takes the steps away)
            if pic.coarse {
                pic.smooth(1);
            }
            ed.terrain_x.stamp_picture = Some((path, pic));
        }
        Err(e) => ed.error(format!("{}: {e}", tr("The picture could not be read", "Не удалось прочитать картинку"))),
    }
}

fn to_ground_options(ui: &mut egui::Ui, st: &mut UiState, ed: &mut Editor, actions: &mut Vec<Action>) {
    let picked = ed.selection().iter().filter(|s| !matches!(s, Sel::Spline(..))).count();
    let layers: Vec<String> = ed.doc.as_ref().map(|d| d.global.ground_textures.iter().map(|g| std::path::Path::new(&g.texture.replace('\\', "/")).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()).collect()).unwrap_or_default();
    let set = &mut ed.terrain_x.to_ground;
    if set.layer >= layers.len() {
        set.layer = layers.len().saturating_sub(1);
    }
    ui.label(RichText::new(format!("{} {picked}", tr("Objects picked:", "Выбрано объектов:"))).strong());
    let r = check(ui, &mut set.shape, tr("Shape the ground", "Форма земли"));
    help(st, &r, tr("The ground under the objects takes the height of their top (the faces that look up), and round them eases back to its own height", "Земля под объектами принимает высоту их верха (граней, смотрящих вверх), а вокруг плавно возвращается к своей высоте"));
    egui::Grid::new("to ground").num_columns(2).spacing(Vec2::new(8.0, 6.0)).show(ui, |ui| {
        ui.label(tr("Height offset", "Сдвиг высоты"));
        let r = ui.add_enabled(set.shape, egui::DragValue::new(&mut set.offset).speed(0.02).range(-20.0..=20.0).fixed_decimals(2).suffix(" m"));
        help(st, &r, tr("Added to the top's height: a little below zero keeps the surface of an object that stays showing over the ground", "Добавляется к высоте верха: немного ниже нуля, и поверхность оставленного объекта видна над землёй"));
        ui.end_row();
        ui.label(tr("Blend width", "Ширина перехода"));
        let r = ui.add_enabled(set.shape, egui::DragValue::new(&mut set.blend).speed(0.2).range(0.0..=100.0).fixed_decimals(1).suffix(" m"));
        help(st, &r, tr("How far round the objects the ground eases from their edge back to its own height (0: a step at the edge)", "Как далеко вокруг объектов земля плавно переходит от их края к своей высоте (0: уступ по краю)"));
        ui.end_row();
    });
    let r = check(ui, &mut set.paint, tr("Paint the ground", "Покрасить землю"));
    help(st, &r, tr("The ground under the objects is painted with the ground layer chosen", "Земля под объектами красится выбранным слоем земли"));
    egui::Grid::new("to ground paint").num_columns(2).spacing(Vec2::new(8.0, 6.0)).show(ui, |ui| {
        ui.label(tr("Material", "Материал"));
        let shown = layers.get(set.layer).cloned().unwrap_or_else(|| tr("none", "нет").into());
        let r = ui
            .add_enabled_ui(set.paint && !layers.is_empty(), |ui| {
                egui::ComboBox::from_id_salt("to ground layer").selected_text(shown).show_ui(ui, |ui| {
                    for (i, name) in layers.iter().enumerate() {
                        let label = if i == 0 { format!("{name} ({})", tr("base ground", "основа")) } else { name.clone() };
                        ui.selectable_value(&mut set.layer, i, label);
                    }
                })
            })
            .inner
            .response;
        help(st, &r, tr("One of the map's ground layers (the Paint tool adds more)", "Один из слоёв земли карты (инструмент «Покраска» добавляет новые)"));
        ui.end_row();
        ui.label(tr("Paint edge", "Край покраски"));
        let r = ui.add_enabled(set.paint, egui::DragValue::new(&mut set.paint_edge).speed(0.1).range(0.0..=50.0).fixed_decimals(1).suffix(" m"));
        help(st, &r, tr("How far out the paint fades round the objects' edge (0: a sharp edge)", "Как далеко за краем объектов затухает покраска (0: резкий край)"));
        ui.end_row();
    });
    let r = check(ui, &mut set.remove, tr("Remove the objects afterwards", "Удалить объекты после"));
    help(st, &r, tr("On: the objects go once the ground has their shape. Off: they stay where they are (one standing on the ground keeps its height)", "Включено: объекты удаляются, когда земля приняла их форму. Выключено: они остаются на месте (стоящий на земле сохраняет свою высоту)"));
    ui.add_space(4.0);
    let r = ui.add_enabled(picked > 0 && ed.doc.is_some(), egui::Button::new(icons::labelled(Icon::Ground, tr("Turn into ground", "Превратить в землю"))).min_size(Vec2::new(ui.available_width(), 26.0)));
    help(st, &r, tr("The picked objects become the ground, as set above. One undo step", "Выбранные объекты становятся землёй, как задано выше. Один шаг отмены"));
    if r.clicked() {
        actions.push(Action::ObjectsToGround);
    }
}
