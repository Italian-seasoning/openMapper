//! The Roads tool's crossing tool: with the box ticked a click on a road puts a pedestrian
//! crossing into it there (see [`crate::crossing_insert`]), until it is switched off.

use egui::Margin;

use crate::editor::Editor;
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::ui::check;

/// Its tick box and, while it is on, whether the crossing gets lights.
pub fn options(ui: &mut egui::Ui, ed: &mut Editor) {
    let others = ed.bus_pocket || ed.fork_tool || ed.roundabout || ed.multi.on;
    let r = check(ui, &mut ed.insert_crossing.on, icons::labelled(Icon::Walk, tr("Insert crossing", "Вставить переход")));
    let r = r.on_hover_text(tr("Tick it, then press on a road: a short piece of the same road is cut in there with zebra bars, lowered kerbs and a footpath across joined to the footways on both sides. Cars give way to people on it. One undo takes it away; in its properties it can get lights or be taken out again", "Включите и нажмите на дорогу: в неё вставляется короткий кусок той же дороги с зеброй, опущенными бордюрами и тропой поперёк, соединённой с тротуарами с обеих сторон. Машины уступают людям на нём. Одна отмена убирает его; в его свойствах можно добавить светофор или убрать переход"));
    if r.changed() && ed.insert_crossing.on {
        ed.bus_pocket = false;
        ed.fork_tool = false;
        ed.roundabout = false;
        if ed.multi.on {
            ed.multi.on = false;
            ed.multi.stop();
        }
        ed.replan = true;
    } else if ed.insert_crossing.on && others && !ed.insert_crossing.others_were {
        // (another of the Roads tool's tools ticked: this one gives way)
        ed.insert_crossing.on = false;
    }
    ed.insert_crossing.others_were = ed.bus_pocket || ed.fork_tool || ed.roundabout || ed.multi.on;
    if !ed.insert_crossing.on {
        return;
    }
    egui::Frame::new().inner_margin(Margin { left: 18, ..Default::default() }).show(ui, |ui| {
        check(ui, &mut ed.insert_crossing.lights, tr("With lights on request", "Со светофором по вызову")).on_hover_text(tr("Lights that stay green for the vehicles until somebody waiting at the crossing asks, with heads for the cars and for the people on both kerbs", "Светофор, который горит зелёным для транспорта, пока ожидающий у перехода не вызовет, с головками для машин и для людей на обоих бордюрах"));
    });
}
