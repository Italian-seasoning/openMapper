//! The Traffic rules tool's window and what it draws over the view: the signs on the arms of
//! openMapper's junctions, the lanes for cars coloured by their speed limit (or their traffic
//! density) with a small legend, and what a click would do at the cursor.

use egui::{Color32, Pos2, RichText, Sense, Stroke, Vec2};
use glam::{DVec2, DVec3};

use crate::assets::Assets;
use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::theme::pal;
use crate::traffic_rules::{sign_pos, ArmSign, Colour, Item, RuledLane, Sign, SignedArm, Tab, TrafficTool, DENSITIES, OVERTAKING, SPEEDS};
use crate::ui::check;
use crate::ui_edit::rule_name;

/// Text centred on `c` by its glyphs (a label's box reaches below the line and stood high).
fn centred_text(p: &egui::Painter, c: Pos2, text: String, size: f32, colour: Color32) {
    let galley = p.layout_no_wrap(text, egui::FontId::proportional(size), colour);
    let at = c - galley.size() * 0.5 + Vec2::new(0.0, size * 0.04);
    p.galley(at, galley, colour);
}

/// A triangle's points drawn round `c` and the same shrunk towards its inside by `k`.
fn shrunk(pts: &[Pos2; 3], k: f32) -> Vec<Pos2> {
    let side = |a: Pos2, b: Pos2| (a - b).length();
    let (la, lb, lc) = (side(pts[1], pts[2]), side(pts[0], pts[2]), side(pts[0], pts[1]));
    let w = la + lb + lc;
    let inner = Pos2::new((la * pts[0].x + lb * pts[1].x + lc * pts[2].x) / w, (la * pts[0].y + lb * pts[1].y + lc * pts[2].y) / w);
    pts.iter().map(|p| inner + (*p - inner) * k).collect()
}

/// A sign drawn at `c`, `size` across: the priority road a yellow diamond edged in white, give
/// way a white triangle on its point edged in red, no sign a grey ring, automatic an "A". Each
/// fills the same square round `c`.
fn paint_sign(p: &egui::Painter, c: Pos2, size: f32, sign: Option<ArmSign>) {
    let h = size * 0.5;
    match sign {
        Some(ArmSign::Priority) => {
            let pts = vec![c + Vec2::new(0.0, -h), c + Vec2::new(h, 0.0), c + Vec2::new(0.0, h), c + Vec2::new(-h, 0.0)];
            p.add(egui::Shape::convex_polygon(pts, Color32::WHITE, Stroke::new(1.0, Color32::from_gray(60))));
            let k = h * 0.62;
            let inner = vec![c + Vec2::new(0.0, -k), c + Vec2::new(k, 0.0), c + Vec2::new(0.0, k), c + Vec2::new(-k, 0.0)];
            p.add(egui::Shape::convex_polygon(inner, Color32::from_rgb(250, 200, 30), Stroke::NONE));
        }
        Some(ArmSign::GiveWay) => {
            // (as wide as it is high, its box centred on `c`)
            let pts = [c + Vec2::new(-h, -h * 0.87), c + Vec2::new(h, -h * 0.87), c + Vec2::new(0.0, h * 0.87)];
            p.add(egui::Shape::convex_polygon(pts.to_vec(), Color32::from_rgb(210, 30, 30), Stroke::new(1.0, Color32::from_gray(60))));
            p.add(egui::Shape::convex_polygon(shrunk(&pts, 0.55), Color32::WHITE, Stroke::NONE));
        }
        Some(ArmSign::Plain) => {
            p.circle(c, h * 0.92, Color32::from_black_alpha(90), Stroke::new(h * 0.16, Color32::from_gray(210)));
        }
        None => {
            p.circle(c, h * 0.92, Color32::from_gray(70), Stroke::new(1.0, Color32::from_gray(200)));
            centred_text(p, c, "A".into(), size * 0.55, Color32::WHITE);
        }
    }
}

/// The colour of a speed limit, from slow (purple, red) to fast (blue); grey for none.
fn speed_colour(v: Option<f64>) -> Color32 {
    match v {
        None => Color32::from_gray(215),
        Some(v) if v <= 30.5 => Color32::from_rgb(220, 60, 60),
        Some(v) if v <= 50.5 => Color32::from_rgb(240, 150, 40),
        Some(v) if v <= 60.5 => Color32::from_rgb(230, 215, 60),
        Some(v) if v <= 80.5 => Color32::from_rgb(90, 195, 85),
        Some(v) if v <= 100.5 => Color32::from_rgb(50, 175, 210),
        Some(_) => Color32::from_rgb(110, 110, 245),
    }
}

/// The speed bins of the legend: (shown, a speed of the bin).
const SPEED_BINS: [(&str, Option<f64>); 6] = [("≤ 30", Some(30.0)), ("40–50", Some(50.0)), ("60", Some(60.0)), ("70–80", Some(80.0)), ("90–100", Some(100.0)), ("> 100", Some(120.0))];

/// The colour of a traffic density: none grey, thin blue, as usual green, dense red.
fn density_colour(v: f64) -> Color32 {
    match v {
        v if v <= 0.001 => Color32::from_gray(215),
        v if v < 0.5 => Color32::from_rgb(70, 120, 230),
        v if v < 0.95 => Color32::from_rgb(60, 185, 200),
        v if v <= 1.05 => Color32::from_rgb(90, 195, 85),
        v if v <= 2.0 => Color32::from_rgb(240, 150, 40),
        _ => Color32::from_rgb(220, 60, 60),
    }
}

const DENSITY_BINS: [(&str, f64); 6] = [("0", 0.0), ("< 0.5", 0.3), ("0.5–1", 0.7), ("1", 1.0), ("1–2", 1.5), ("> 2", 3.0)];

/// A number as a sign or a label has it: whole numbers without a point.
fn num(v: f64) -> String {
    if (v - v.round()).abs() < 0.01 {
        format!("{v:.0}")
    } else {
        format!("{v:.1}")
    }
}

/// A speed limit sign at `c`, `size` across: a white disc in a red ring with the number.
fn paint_speed(p: &egui::Painter, c: Pos2, size: f32, kmh: f64) {
    let r = size * 0.5;
    p.circle(c, r, Color32::WHITE, Stroke::new(1.0, Color32::from_gray(70)));
    p.circle_stroke(c, r * 0.8, Stroke::new(r * 0.32, Color32::from_rgb(205, 30, 30)));
    let text = num(kmh);
    let font = if text.len() >= 3 { size * 0.36 } else { size * 0.46 };
    centred_text(p, c, text, font, Color32::BLACK);
}

/// The overtaking ban: a white disc in a red ring, a red car beside a black one.
fn paint_ban(p: &egui::Painter, c: Pos2, size: f32) {
    let r = size * 0.5;
    p.circle(c, r, Color32::WHITE, Stroke::new(1.0, Color32::from_gray(70)));
    p.circle_stroke(c, r * 0.8, Stroke::new(r * 0.32, Color32::from_rgb(205, 30, 30)));
    let car = |dx: f32, colour: Color32| {
        let body = egui::Rect::from_center_size(c + Vec2::new(dx, r * 0.12), Vec2::new(r * 0.36, r * 0.26));
        p.rect_filled(body, 1.0, colour);
        let top = egui::Rect::from_center_size(c + Vec2::new(dx, -r * 0.08), Vec2::new(r * 0.22, r * 0.18));
        p.rect_filled(top, 1.0, colour);
    };
    car(-r * 0.22, Color32::BLACK);
    car(r * 0.22, Color32::from_rgb(205, 30, 30));
}

/// A traffic density at `c`: a blue square with "×" and the factor.
fn paint_density(p: &egui::Painter, c: Pos2, size: f32, v: f64) {
    let rect = egui::Rect::from_center_size(c, Vec2::splat(size * 0.92));
    p.rect(rect, size * 0.14, Color32::from_rgb(35, 95, 195), Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Inside);
    let text = format!("×{}", num(v));
    let font = if text.chars().count() >= 4 { size * 0.3 } else { size * 0.38 };
    centred_text(p, c, text, font, Color32::WHITE);
}

/// The end of a rule: a white disc in a grey ring crossed by black lines.
fn paint_end(p: &egui::Painter, c: Pos2, size: f32) {
    let r = size * 0.5;
    p.circle(c, r, Color32::WHITE, Stroke::new(1.0, Color32::from_gray(70)));
    p.circle_stroke(c, r * 0.85, Stroke::new(r * 0.12, Color32::from_gray(150)));
    for k in [-0.3f32, 0.0, 0.3] {
        let d = Vec2::new(r * 0.55, -r * 0.55);
        let o = Vec2::new(r * k, r * k);
        p.line_segment([c - d + o, c + d + o], Stroke::new(r * 0.08, Color32::BLACK));
    }
}

/// Buses only: a blue disc with "BUS".
fn paint_bus(p: &egui::Painter, c: Pos2, size: f32) {
    p.circle(c, size * 0.5, Color32::from_rgb(25, 80, 175), Stroke::new(1.0, Color32::WHITE));
    centred_text(p, c, "BUS".into(), size * 0.3, Color32::WHITE);
}

/// No cars (or no trucks: `truck`): a white disc in a red ring with a black car (a truck).
fn paint_no(p: &egui::Painter, c: Pos2, size: f32, truck: bool) {
    let r = size * 0.5;
    p.circle(c, r, Color32::WHITE, Stroke::new(1.0, Color32::from_gray(70)));
    p.circle_stroke(c, r * 0.8, Stroke::new(r * 0.32, Color32::from_rgb(205, 30, 30)));
    if truck {
        p.rect_filled(egui::Rect::from_center_size(c + Vec2::new(-r * 0.08, 0.0), Vec2::new(r * 0.5, r * 0.36)), 1.0, Color32::BLACK);
        p.rect_filled(egui::Rect::from_center_size(c + Vec2::new(r * 0.26, r * 0.06), Vec2::new(r * 0.18, r * 0.24)), 1.0, Color32::BLACK);
    } else {
        p.rect_filled(egui::Rect::from_center_size(c + Vec2::new(0.0, r * 0.1), Vec2::new(r * 0.6, r * 0.24)), 1.0, Color32::BLACK);
        p.rect_filled(egui::Rect::from_center_size(c + Vec2::new(0.0, -r * 0.1), Vec2::new(r * 0.34, r * 0.18)), 1.0, Color32::BLACK);
    }
}

/// One of a road piece's signs.
fn paint_road_sign(p: &egui::Painter, c: Pos2, size: f32, sign: Sign) {
    match sign {
        Sign::Speed(v) => paint_speed(p, c, size, v),
        Sign::NoOvertaking => paint_ban(p, c, size),
        Sign::Density(v) => paint_density(p, c, size, v),
        Sign::BusOnly => paint_bus(p, c, size),
        Sign::NoCars => paint_no(p, c, size, false),
        Sign::Trucks(v) if v <= 0.001 => paint_no(p, c, size, true),
        Sign::Trucks(v) => {
            let rect = egui::Rect::from_center_size(c, Vec2::splat(size * 0.92));
            p.rect(rect, size * 0.14, Color32::from_gray(90), Stroke::new(1.0, Color32::WHITE), egui::StrokeKind::Inside);
            centred_text(p, c, format!("T×{}", num(v)), size * 0.3, Color32::WHITE);
        }
    }
}

/// What a tile of the panel (or a sign dragged onto the map) looks like.
fn paint_item(p: &egui::Painter, c: Pos2, size: f32, item: Item) {
    match item {
        Item::Arm(s) => paint_sign(p, c, size, s),
        Item::Speed(v) => paint_speed(p, c, size, v),
        Item::Overtaking => paint_ban(p, c, size),
        Item::Density(v) => paint_density(p, c, size, v),
        Item::Erase(_) => paint_end(p, c, size),
    }
}

/// What an item puts on, in words.
fn item_name(item: Item) -> String {
    match item {
        Item::Arm(Some(s)) => s.label().to_string(),
        Item::Arm(None) => tr("Automatic", "Автоматически").to_string(),
        Item::Speed(v) => format!("{} {}", num(v), tr("km/h", "км/ч")),
        Item::Overtaking => rule_name(OVERTAKING).to_string(),
        Item::Density(v) => format!("{} ×{}", tr("Density", "Плотность"), num(v)),
        Item::Erase(Tab::Speed) => tr("End of the speed limit", "Конец ограничения скорости").to_string(),
        Item::Erase(Tab::Overtaking) => tr("End of the overtaking ban", "Конец запрета обгона").to_string(),
        Item::Erase(_) => tr("Density as the map's own", "Плотность как у карты").to_string(),
    }
}

/// What an item does, for its tile's help.
fn item_help(item: Item) -> &'static str {
    match item {
        Item::Arm(Some(ArmSign::Priority)) => tr("Its traffic straight on and round the kerb goes first", "Его движение прямо и в сторону бордюра едет первым"),
        Item::Arm(Some(ArmSign::GiveWay)) => tr("Its traffic waits for the others", "Его движение ждёт остальных"),
        Item::Arm(Some(ArmSign::Plain)) => tr("No rule: who comes first goes first", "Без правила: кто первым подъехал, тот и едет"),
        Item::Arm(None) => tr("As the junction's main road gives it: the road through goes first, the others give way", "Как задаёт главная дорога перекрёстка: сквозная дорога едет первой, остальные уступают"),
        Item::Speed(_) => tr("The AI drives no faster on the road's lanes for cars; the player's bus shows the limit", "ИИ едет по полосам дороги для машин не быстрее; автобус игрока показывает ограничение"),
        Item::Overtaking => tr("The AI does not overtake on the road's lanes for cars", "ИИ не обгоняет на полосах дороги для машин"),
        Item::Density(_) => tr("How much AI traffic the lanes get, times the map's own: 0 none, 2 twice as much", "Сколько трафика ИИ получают полосы, во сколько раз больше обычного для карты: 0 нет, 2 вдвое больше"),
        Item::Erase(_) => tr("A click takes the rule off the road", "Клик убирает правило с дороги"),
    }
}

/// A tile of the panel: its sign over a short name, clicked to arm it, dragged onto the map.
fn tile(ui: &mut egui::Ui, t: &mut TrafficTool, item: Item, caption: &str, now: bool) {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(52.0, 58.0), Sense::click_and_drag());
    let on = t.armed() == item;
    if on || r.hovered() {
        ui.painter().rect_filled(rect, 5.0, if on { pal().selection } else { pal().hover });
    }
    // (what the junction arm under the cursor has now: a green frame and a tick in the corner)
    if now {
        let green = Color32::from_rgb(70, 190, 90);
        ui.painter().rect_stroke(rect.shrink(1.0), 5.0, Stroke::new(2.0, green), egui::StrokeKind::Inside);
        let c = rect.right_top() + Vec2::new(-8.0, 8.0);
        ui.painter().circle_filled(c, 7.0, green);
        ui.painter().line(vec![c + Vec2::new(-3.5, 0.0), c + Vec2::new(-1.0, 2.5), c + Vec2::new(3.5, -2.5)], Stroke::new(1.8, Color32::WHITE));
    }
    paint_item(ui.painter(), rect.center_top() + Vec2::new(0.0, 22.0), 34.0, item);
    ui.painter().text(rect.center_bottom() - Vec2::new(0.0, 4.0), egui::Align2::CENTER_BOTTOM, caption, egui::FontId::proportional(10.5), if on { pal().selection_text } else { pal().text_dim });
    let r = r.on_hover_text(format!("{}\n{}", item_name(item), item_help(item)));
    if r.clicked() {
        t.arm(item);
    }
    if r.drag_started() {
        t.arm(item);
        t.dragging = Some(item);
    }
}

/// The Traffic rules tool's panel on the left: what a click puts down (a catalogue of signs in
/// four tabs), on what (a piece or the whole road), what the view shows, the rules of the
/// selected roads by lane and the other windows for traffic. True: the map check is asked for.
pub fn panel(ui: &mut egui::Ui, ed: &mut Editor, lib: &crate::library::Library, presets: &[crate::path_rules::Preset], actions: &mut Vec<crate::ui::Action>) -> bool {
    let mut t = ed.traffic_rules.settings();
    let seen = ed.traffic_rules.arm_seen;
    let mut remake = false;
    let mut check_map = false;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
        for tab in Tab::ALL {
            let text = match tab {
                Tab::RightOfWay => tr("Right of way", "Право проезда"),
                Tab::Speed => tr("Speed", "Скорость"),
                Tab::Overtaking => tr("Overtaking", "Обгон"),
                Tab::Density => tr("Density", "Плотность"),
            };
            if ui.add(egui::Button::new(text).selected(t.tab == tab).min_size(Vec2::new(0.0, 26.0))).clicked() && t.tab != tab {
                t.tab = tab;
                t.erase = false;
            }
        }
    });
    ui.add_space(2.0);
    let hint = match t.tab {
        Tab::RightOfWay => tr("Click a road where it comes into a junction made by openMapper, or drag a sign onto it", "Кликните дорогу там, где она входит в перекрёсток, построенный openMapper, или перетащите на неё знак"),
        Tab::Speed => tr("Click a road to put the limit on its lanes for cars, or drag the sign onto it", "Кликните дорогу, чтобы поставить ограничение на её полосы для машин, или перетащите знак на неё"),
        Tab::Overtaking => tr("A click bans overtaking on the road's lanes for cars", "Клик запрещает обгон на полосах дороги для машин"),
        Tab::Density => tr("Click a road to set how much AI traffic its lanes get", "Кликните дорогу, чтобы задать, сколько трафика ИИ получают её полосы"),
    };
    ui.label(RichText::new(hint).small().color(pal().text_dim));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
        match t.tab {
            Tab::RightOfWay => {
                for s in [ArmSign::Priority, ArmSign::GiveWay, ArmSign::Plain] {
                    tile(ui, &mut t, Item::Arm(Some(s)), s.short(), seen.is_some_and(|(x, _)| x == s));
                }
                tile(ui, &mut t, Item::Arm(None), tr("Auto", "Авто"), seen.is_some_and(|(_, by_hand)| !by_hand));
            }
            Tab::Speed => {
                for v in SPEEDS {
                    tile(ui, &mut t, Item::Speed(v), &format!("{} {}", num(v), tr("km/h", "км/ч")), false);
                }
                tile(ui, &mut t, Item::Erase(Tab::Speed), tr("Remove", "Убрать"), false);
            }
            Tab::Overtaking => {
                tile(ui, &mut t, Item::Overtaking, tr("Ban", "Запрет"), false);
                tile(ui, &mut t, Item::Erase(Tab::Overtaking), tr("Remove", "Убрать"), false);
            }
            Tab::Density => {
                for v in DENSITIES {
                    tile(ui, &mut t, Item::Density(v), &format!("×{}", num(v)), false);
                }
                tile(ui, &mut t, Item::Erase(Tab::Density), tr("Remove", "Убрать"), false);
            }
        }
    });
    // (a value of one's own, besides the tiles)
    match t.tab {
        Tab::Speed => {
            ui.horizontal(|ui| {
                ui.label(tr("Own speed", "Своя скорость"));
                if ui.add(egui::DragValue::new(&mut t.speed).range(5.0..=250.0).speed(1.0).max_decimals(0).suffix(tr(" km/h", " км/ч"))).changed() {
                    t.erase = false;
                }
            });
        }
        Tab::Density => {
            ui.horizontal(|ui| {
                ui.label(tr("Own factor", "Свой множитель"));
                if ui.add(egui::DragValue::new(&mut t.density).range(0.0..=10.0).speed(0.05).max_decimals(2).prefix("×")).changed() {
                    t.erase = false;
                }
            });
        }
        _ => {}
    }
    ui.add_space(4.0);
    if t.tab == Tab::RightOfWay {
        // (what the arm last under the cursor has: its tile is ticked above)
        let now = match seen {
            Some((s, true)) => format!("{} {} ({})", tr("The arm under the cursor:", "Въезд под курсором:"), s.label(), tr("set by hand", "задан вручную")),
            Some((s, false)) => format!("{} {} ({})", tr("The arm under the cursor:", "Въезд под курсором:"), s.label(), tr("automatic, from the main road", "автоматически, по главной дороге")),
            None => tr("Point at a junction's arm: the tile of what it has now gets a tick", "Наведите на въезд перекрёстка: плитка того, что на нём сейчас, получит галочку").to_string(),
        };
        ui.label(RichText::new(now).small().color(if seen.is_some() { pal().text } else { pal().text_dim }));
        ui.add_space(2.0);
        ui.label(RichText::new(tr("Junctions made before have no right of way written until they are made again", "У перекрёстков, построенных раньше, право проезда не записано, пока их не перестроят")).small().color(pal().text_dim));
        if ui.button(icons::labelled(Icon::Junction, tr("Make the junctions again", "Перестроить перекрёстки"))).clicked() {
            remake = true;
        }
    } else {
        ui.horizontal(|ui| {
            ui.label(RichText::new(tr("Put on", "Ставить на")).color(pal().text_dim));
            if ui.selectable_label(!t.whole_road, tr("This piece", "Этот кусок")).on_hover_text(tr("Only the road piece clicked (between two of its points)", "Только кликнутый кусок дороги (между двумя её точками)")).clicked() {
                t.whole_road = false;
            }
            if ui.selectable_label(t.whole_road, tr("The whole road", "Всю дорогу")).on_hover_text(tr("Every piece of the road of that type, up to its junctions", "Все куски дороги этого типа до перекрёстков")).clicked() {
                t.whole_road = true;
            }
        });
        ui.label(RichText::new(tr("Shift+click or a double-click: the whole road", "Shift+клик или двойной клик: вся дорога")).small().color(pal().text_dim));
    }
    ui.add_space(6.0);
    egui::CollapsingHeader::new(icons::heading(Icon::Visible, tr("In the view", "На виде"))).id_salt("traffic view").default_open(true).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new(tr("Lanes coloured by", "Цвет полос по")).color(pal().text_dim));
            ui.selectable_value(&mut t.colour, Colour::Speed, tr("speed", "скорости"));
            ui.selectable_value(&mut t.colour, Colour::Density, tr("density", "плотности"));
            ui.selectable_value(&mut t.colour, Colour::Off, tr("none", "нет"));
        });
        check(ui, &mut t.show_signs, tr("Signs of the roads' rules, a row on each piece", "Знаки правил дорог, по ряду на каждый кусок"));
        check(ui, &mut t.show_card, tr("Beside the cursor: the rules of the road under it", "У курсора: правила дороги под ним"));
    });
    ui.add_space(4.0);
    egui::CollapsingHeader::new(icons::heading(Icon::Route, tr("Rules by lane", "Правила по полосам"))).id_salt("traffic by lane").default_open(false).show(ui, |ui| {
        if ed.selection().iter().any(|s| matches!(s, crate::doc::Sel::Spline(..))) {
            crate::ui_path_rules::section(ui, ed, lib, presets, actions);
        } else {
            ui.label(RichText::new(tr("Select roads with the Select tool (Shift+click adds more) to set a rule on one lane of them, copy a lane's rules to the others or keep them as a preset", "Выделите дороги инструментом «Выбор» (Shift+клик добавляет ещё), чтобы поставить правило на одну их полосу, скопировать правила полосы на другие или сохранить их как пресет")).small().color(pal().text_dim));
        }
    });
    ui.add_space(4.0);
    egui::CollapsingHeader::new(icons::heading(Icon::Traffic, tr("More for traffic", "Ещё для движения"))).id_salt("traffic more").default_open(false).show(ui, |ui| {
        let w = ui.available_width();
        let button = |ui: &mut egui::Ui, icon: Icon, text: &str, help: &str| ui.add(egui::Button::new(icons::labelled(icon, text)).min_size(Vec2::new(w, 24.0))).on_hover_text(help).clicked();
        if button(ui, Icon::Road, tr("Rules of road types…", "Правила типов дорог…"), tr("A speed limit, a density and lanes for buses kept with a road type, for every road of it", "Ограничение скорости, плотность и полосы для автобусов в типе дороги, для всех дорог этого типа")) {
            actions.push(crate::ui::Action::RoadTypes);
        }
        if button(ui, Icon::Crossing, tr("Crossing editor: traffic lights…", "Редактор перекрёстка: светофоры…"), tr("The phases of a crossing's lights are edited in the crossing editor, on its Traffic lights page: which way goes when, the conflicts of a plan, the lamps for pedestrians. Select the crossing first, or pick it from the list there", "Фазы светофоров перекрёстка правятся в редакторе перекрёстка, на его странице «Светофоры»: кто когда едет, конфликты плана, пешеходные секции. Сначала выделите перекрёсток или выберите его там из списка")) {
            actions.push(crate::ui::Action::CrossingLights);
        }
        if button(ui, Icon::Junction, tr("Complex junction editor…", "Редактор сложных перекрёстков…"), tr("Lanes joined across a junction, turn lanes, signs and lights of a junction made to measure", "Соединения полос через перекрёсток, полосы поворота, знаки и светофоры перекрёстка по мерке")) {
            actions.push(crate::ui::Action::ComplexJunctions);
        }
        if button(ui, Icon::Car, tr("Traffic and AI…", "Трафик и ИИ…"), tr("The map's vehicles and how many of them drive, by the hour", "Машины карты и сколько их ездит по часам")) {
            actions.push(crate::ui::Action::Traffic);
        }
        if button(ui, Icon::FactCheck, tr("Check map…", "Проверить карту…"), tr("Among the rest: lanes leading nowhere, lights in conflict, car parks the game cannot use", "Среди прочего: полосы в никуда, конфликтующие светофоры, стоянки, которыми игра не сможет пользоваться")) {
            check_map = true;
        }
    });
    // (what the panel changed, and not what the editor did meanwhile)
    let s = &mut ed.traffic_rules;
    (s.tab, s.sign, s.speed, s.density, s.erase, s.whole_road, s.colour, s.show_signs, s.show_card) = (t.tab, t.sign, t.speed, t.density, t.erase, t.whole_road, t.colour, t.show_signs, t.show_card);
    if t.dragging.is_some() {
        s.dragging = t.dragging;
    }
    if remake {
        let n = ed.remake_all_junctions();
        ed.toast(format!("{} {n}", tr("Junctions made again:", "Перекрёстков перестроено:")));
    }
    check_map
}

/// A sign dragged out of the panel: under the pointer while held, put down on the road (or the
/// junction's arm) it is let go over.
pub fn drag_drop(ctx: &egui::Context, ed: &mut Editor, assets: Option<&mut Assets>, lib: &crate::library::Library, view: egui::Rect) {
    if !ed.traffic_on() || ed.doc.is_none() {
        ed.traffic_rules.dragging = None;
        return;
    }
    let Some(item) = ed.traffic_rules.dragging else { return };
    let pointer = ctx.pointer_latest_pos();
    if ctx.input(|i| i.pointer.any_down()) {
        if let Some(p) = pointer {
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("traffic sign drag")));
            paint_item(&painter, p + Vec2::new(16.0, 16.0), 28.0, item);
        }
        return;
    }
    ed.traffic_rules.dragging = None;
    let shift = ctx.input(|i| i.modifiers.shift);
    if let (Some(p), Some(c), Some(a)) = (pointer, ed.cursor, assets) {
        if view.contains(p) && ed.cursor_in_view {
            ed.traffic_rules_click_at(a, lib, c.truncate(), shift);
        }
    }
}

/// The line of a lane on the view, or None where it is behind the camera (split there).
fn screen_runs(cam: &crate::camera::Camera, view: egui::Rect, pts: &[DVec3]) -> Vec<Vec<Pos2>> {
    let mut runs: Vec<Vec<Pos2>> = vec![Vec::new()];
    for q in pts {
        match crate::selection::project(cam, *q + DVec3::Z * 0.2, view.width(), view.height()) {
            Some((x, y)) => runs.last_mut().unwrap().push(view.min + Vec2::new(x, y)),
            None => runs.push(Vec::new()),
        }
    }
    runs.retain(|r| r.len() >= 2 && r.iter().any(|p| view.expand(50.0).contains(*p)));
    runs
}

/// The arm whose sign or road just outside its junction is nearest `p` (within a few metres).
fn arm_near(arms: &[SignedArm], p: DVec2) -> Option<&SignedArm> {
    arms.iter()
        .map(|a| (crate::roads::dist_to_segment(p, a.pos.truncate() - crate::roads::dir(a.out) * 2.0, a.pos.truncate() + crate::roads::dir(a.out) * 14.0), a))
        .filter(|(d, _)| *d < 7.0)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, a)| a)
}

/// At most this many road pieces' signs are drawn at once.
const SIGNS_MOST: usize = 600;
/// The time a frame gives to gathering lanes while the tool is on.
const GATHER_BUDGET: std::time::Duration = std::time::Duration::from_millis(4);

/// The rules of a lane in words, for the card beside the cursor.
fn lane_line(l: &RuledLane) -> String {
    let mut parts = vec![match l.speed {
        Some(v) => format!("{} {}", num(v), tr("km/h", "км/ч")),
        None => tr("no speed limit", "без ограничения скорости").to_string(),
    }];
    if let Some(v) = l.density_rule {
        parts.push(format!("{} ×{}", tr("density", "плотность"), num(v)));
    }
    if l.no_overtaking {
        parts.push(tr("no overtaking", "обгон запрещён").to_string());
    }
    if let Some(v) = l.priority {
        parts.push(format!("{} {}", tr("priority", "приоритет"), num(v)));
    }
    if let Some(v) = l.trucks {
        parts.push(format!("{} {}", tr("trucks", "грузовики"), num(v)));
    }
    if l.bus {
        parts.push(tr("buses only", "только автобусы").to_string());
    } else if l.no_cars {
        parts.push(tr("no cars", "без легковых").to_string());
    }
    format!("#{}  {}", l.index, parts.join(" · "))
}

/// What the tool draws over the view while it is on: the lanes coloured, a row of signs on
/// each road piece with rules, the signs of the junctions' arms, the road under the cursor
/// marked with its rules beside it.
pub fn paint(ctx: &egui::Context, ed: &mut Editor, assets: &mut Assets, cam: &crate::camera::Camera, view: egui::Rect) {
    if !ed.traffic_on() || ed.doc.is_none() || view.width() < 1.0 {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Background, egui::Id::new("traffic rules"))).with_clip_rect(view);
    let centre = cam.target.truncate();
    // (the lanes as far as they stay apart on the screen, the signs further: they are few)
    let lane_reach = (cam.distance * 4.0).clamp(300.0, 3000.0);
    let sign_reach = (cam.distance * 6.0).clamp(400.0, 6000.0);
    ed.traffic_refresh(assets, centre, lane_reach, GATHER_BUDGET);
    if ed.traffic_tiles().values().any(|t| !t.lanes_done) {
        ctx.request_repaint();
    }
    let t = ed.traffic_rules.settings();
    let cursor = ed.cursor.filter(|_| ed.cursor_in_view);
    let dragging = t.dragging.is_some() || ctx.input(|i| i.pointer.any_down());
    let road = cursor.and_then(|c| ed.road_at(c.truncate())).map(|(k, id, _)| crate::doc::Sel::Spline(k, id));
    let road_name = road.and_then(|r| match r {
        crate::doc::Sel::Spline(k, id) => ed.doc.as_ref()?.spline(k, id).map(|s| s.file.rsplit(['\\', '/']).next().unwrap_or_default().trim_end_matches(".sli").to_string()),
        _ => None,
    });
    let near_tile = |k: &crate::doc::TileKey, reach: f64| {
        let half = crate::doc::tile_size() * 0.5;
        (crate::doc::tile_origin(*k) + DVec2::splat(half) - centre).length() < reach + half * 1.5
    };
    let on_screen = |q: DVec3, margin: f32| -> Option<Pos2> {
        let (x, y) = crate::selection::project(cam, q, view.width(), view.height())?;
        let at = view.min + Vec2::new(x, y);
        view.expand(margin).contains(at).then_some(at)
    };
    let mut card: Vec<String> = Vec::new();
    for (k, tile) in ed.traffic_tiles() {
        if !near_tile(k, lane_reach) {
            continue;
        }
        for l in &tile.lanes {
            let marked = road.is_some() && l.owner == road;
            if marked {
                card.push(lane_line(l));
            }
            if !marked && t.colour == Colour::Off {
                continue;
            }
            // (a lane far off the screen is not drawn: a few hundred metres at the most)
            if on_screen(l.pts[l.pts.len() / 2], 900.0).is_none() {
                continue;
            }
            let runs = screen_runs(cam, view, &l.pts);
            if marked {
                for run in &runs {
                    painter.add(egui::Shape::line(run.clone(), Stroke::new(11.0, pal().accent.gamma_multiply(0.5))));
                }
            }
            if t.colour == Colour::Off {
                continue;
            }
            let c = match t.colour {
                Colour::Density => density_colour(l.density),
                _ => speed_colour(l.speed),
            };
            for run in runs {
                // (a dark edge under it: a light colour stays seen on the asphalt)
                let edge = if l.no_overtaking { Stroke::new(7.0, Color32::from_rgb(170, 20, 20)) } else { Stroke::new(5.0, Color32::from_black_alpha(150)) };
                painter.add(egui::Shape::line(run.clone(), edge));
                painter.add(egui::Shape::line(run, Stroke::new(3.0, c)));
            }
        }
    }
    // a row of signs on each road piece with rules, at its middle; none over another
    if t.show_signs {
        let size = 20.0;
        let mut taken: Vec<egui::Rect> = Vec::new();
        let mut rows: Vec<(f64, Pos2, &[Sign], bool)> = Vec::new();
        for (k, tile) in ed.traffic_tiles() {
            if !near_tile(k, sign_reach) {
                continue;
            }
            for piece in &tile.pieces {
                let d = (piece.at.truncate() - centre).length();
                if d > sign_reach {
                    continue;
                }
                if let Some(at) = on_screen(piece.at + DVec3::Z * 1.0, 0.0) {
                    rows.push((d, at, &piece.signs, road == Some(piece.owner)));
                }
            }
        }
        // (the nearest first: they keep their place when the far ones are left out)
        rows.sort_by(|a, b| b.3.cmp(&a.3).then(a.0.total_cmp(&b.0)));
        for (_, at, signs, marked) in rows {
            let w = signs.len() as f32 * (size + 2.0) + 2.0;
            let area = egui::Rect::from_center_size(at, Vec2::new(w, size + 4.0));
            if taken.iter().any(|r| r.intersects(area)) {
                continue;
            }
            taken.push(area);
            painter.rect_filled(area, 5.0, Color32::from_black_alpha(110));
            if marked {
                painter.rect_stroke(area.expand(1.0), 5.0, Stroke::new(2.0, pal().accent), egui::StrokeKind::Outside);
            }
            let mut c = Pos2::new(area.left() + 2.0 + size * 0.5, at.y);
            for s in signs {
                paint_road_sign(&painter, c, size, *s);
                c.x += size + 2.0;
            }
            if taken.len() >= SIGNS_MOST {
                break;
            }
        }
    }
    // the signs on the junctions' arms
    let arms = ed.traffic_signs(assets, centre, lane_reach.min(1500.0));
    let hover = cursor.and_then(|c| arm_near(arms, c.truncate())).map(|a| (a.junction, a.out, a.sign, a.by_hand));
    // (each sign says what it is beside it, "Auto" when the main road gives it; none over another)
    let mut captions: Vec<egui::Rect> = Vec::new();
    for a in arms {
        let Some(at) = on_screen(sign_pos(a) + DVec3::Z * 1.0, 0.0) else { continue };
        if t.tab == Tab::RightOfWay && hover.is_some_and(|h| (h.0, h.1) == (a.junction, a.out)) {
            painter.circle_filled(at, 17.0, pal().accent.gamma_multiply(0.5));
            painter.circle_stroke(at, 17.0, Stroke::new(2.0, pal().accent));
        }
        paint_sign(&painter, at, 20.0, Some(a.sign));
        // (set by hand: a small dot under it)
        if a.by_hand {
            painter.circle_filled(at + Vec2::new(0.0, 14.0), 3.0, pal().accent);
        }
        if captions.len() < 300 {
            let text = if a.by_hand { a.sign.short().to_string() } else { format!("{} · {}", tr("Auto", "Авто"), a.sign.short()) };
            let galley = painter.layout_no_wrap(text, egui::FontId::proportional(10.5), Color32::WHITE);
            let rect = egui::Rect::from_min_size(at + Vec2::new(13.0, -galley.size().y * 0.5 - 2.0), galley.size() + Vec2::new(8.0, 4.0));
            if !captions.iter().any(|r| r.intersects(rect)) {
                painter.rect_filled(rect, 3.0, if a.by_hand { pal().accent.gamma_multiply(0.85) } else { Color32::from_black_alpha(150) });
                painter.galley(rect.min + Vec2::new(4.0, 2.0), galley, Color32::WHITE);
                captions.push(rect);
            }
        }
    }
    if let Some((_, _, sign, by_hand)) = hover {
        ed.traffic_rules.arm_seen = Some((sign, by_hand));
    }
    // what a click would do, at the cursor, and what the road there has
    if let Some(c) = cursor.filter(|_| !dragging) {
        if let Some((x, y)) = crate::selection::project(cam, c, view.width(), view.height()) {
            let at = view.min + Vec2::new(x + 16.0, y + 8.0);
            let whole = t.tab != Tab::RightOfWay && (t.whole_road || ctx.input(|i| i.modifiers.shift));
            let mut what = item_name(t.armed());
            if whole {
                what = format!("{what} · {}", tr("whole road", "вся дорога"));
            }
            if t.tab == Tab::RightOfWay {
                what = match hover {
                    Some((_, _, sign, by_hand)) => format!("{what}   ({}: {}, {})", tr("now", "сейчас"), sign.label(), if by_hand { tr("set by hand", "задан вручную") } else { tr("from the main road", "по главной дороге") }),
                    None => format!("{what}: {}", tr("no arm of a junction made by openMapper here", "здесь нет въезда перекрёстка, построенного openMapper")),
                };
            }
            if t.show_card && road.is_some() {
                road_card(ctx, at, road_name.as_deref().unwrap_or_default(), &card, &what);
            } else {
                crate::theme::view_label(&painter, at, what, 12.0);
            }
        }
    }
    if t.colour != Colour::Off {
        legend(ctx, t.colour, view);
    }
}

/// The road under the cursor and the rules of its lanes for cars, beside the cursor.
fn road_card(ctx: &egui::Context, at: Pos2, name: &str, lanes: &[String], click: &str) {
    egui::Area::new(egui::Id::new("traffic rules card")).order(egui::Order::Tooltip).fixed_pos(at).interactable(false).show(ctx, |ui| {
        egui::Frame::new().fill(pal().window.gamma_multiply(0.95)).stroke(Stroke::new(1.0, pal().border)).corner_radius(4.0).inner_margin(6.0).show(ui, |ui| {
            ui.set_max_width(340.0);
            ui.label(RichText::new(name).small().strong());
            if lanes.is_empty() {
                ui.label(RichText::new(tr("No lanes for cars", "Нет полос для машин")).small().color(pal().text_dim));
            }
            for l in lanes {
                ui.label(RichText::new(l).small());
            }
            ui.separator();
            ui.label(RichText::new(format!("{}: {click}", tr("Click", "Клик"))).small().color(pal().text_dim));
        });
    });
}

/// The colours' meaning, in a corner of the view.
fn legend(ctx: &egui::Context, colour: Colour, view: egui::Rect) {
    egui::Area::new(egui::Id::new("traffic rules legend")).order(egui::Order::Middle).fixed_pos(view.left_bottom() + Vec2::new(10.0, -10.0)).pivot(egui::Align2::LEFT_BOTTOM).interactable(false).show(ctx, |ui| {
        egui::Frame::new().fill(pal().window.gamma_multiply(0.92)).stroke(Stroke::new(1.0, pal().border)).corner_radius(4.0).inner_margin(6.0).show(ui, |ui| {
            let row = |ui: &mut egui::Ui, c: Color32, text: &str, wide: bool| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::new(18.0, 10.0), Sense::hover());
                    if wide {
                        ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(7.0, Color32::from_rgb(170, 20, 20)));
                    }
                    ui.painter().line_segment([r.left_center(), r.right_center()], Stroke::new(3.0, c));
                    ui.label(RichText::new(text).small());
                });
            };
            match colour {
                Colour::Speed => {
                    ui.label(RichText::new(rule_name("speedlimit")).small().strong());
                    for (t, v) in SPEED_BINS {
                        row(ui, speed_colour(v), t, false);
                    }
                    row(ui, speed_colour(None), tr("None", "Нет"), false);
                }
                Colour::Density => {
                    ui.label(RichText::new(rule_name("trafficdensity")).small().strong());
                    for (t, v) in DENSITY_BINS {
                        row(ui, density_colour(v), t, false);
                    }
                }
                Colour::Off => {}
            }
            row(ui, Color32::from_gray(200), rule_name(OVERTAKING), true);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_on_signs_lose_their_point_when_whole() {
        assert_eq!(num(50.0), "50");
        assert_eq!(num(1.5), "1.5");
    }

    #[test]
    fn the_card_says_every_rule_of_a_lane() {
        let lane = RuledLane { pts: Vec::new(), owner: None, index: 2, speed: Some(30.0), density: 1.5, density_rule: Some(1.5), no_overtaking: true, priority: Some(192.0), trucks: None, no_cars: true, bus: true };
        let line = lane_line(&lane);
        assert!(line.starts_with("#2"), "{line}");
        for part in ["30", "1.5", "192"] {
            assert!(line.contains(part), "{line}");
        }
        let plain = RuledLane { speed: None, density_rule: None, no_overtaking: false, priority: None, no_cars: false, bus: false, ..lane };
        assert_eq!(plain.index, 2);
        assert!(!lane_line(&plain).contains("192"));
    }

    #[test]
    fn the_panel_draws_every_tab() {
        let ctx = egui::Context::default();
        ctx.set_fonts(crate::icons::fonts());
        let mut ed = Editor::default();
        let lib = crate::library::roads_for_tests(&[]);
        for tab in Tab::ALL {
            ed.traffic_rules.tab = tab;
            let mut actions = Vec::new();
            let _ = ctx.run_ui(Default::default(), |ui| {
                panel(ui, &mut ed, &lib, &[], &mut actions);
            });
            assert_eq!(ed.traffic_rules.tab, tab);
            assert!(actions.is_empty());
        }
    }

    #[test]
    fn colours_tell_the_bins_apart() {
        let speeds: Vec<Color32> = SPEED_BINS.iter().map(|(_, v)| speed_colour(*v)).chain([speed_colour(None)]).collect();
        for (i, a) in speeds.iter().enumerate() {
            assert!(speeds.iter().skip(i + 1).all(|b| b != a));
        }
        assert_eq!(speed_colour(Some(50.0)), speed_colour(Some(40.0)));
        assert_eq!(density_colour(1.0), DENSITY_BINS.iter().find(|b| b.0 == "1").map(|b| density_colour(b.1)).unwrap());
    }
}
