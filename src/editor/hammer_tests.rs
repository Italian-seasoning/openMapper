use glam::{DVec2, DVec3};

use super::*;
use crate::selection::tests::{add_object, add_spline, flat_map};

/// Two tiles: objects 1 and 2 on the first, 3 on the second, a straight road 20 north from
/// (400, 50) on the first.
fn editor() -> Editor {
    let mut doc = flat_map(2);
    add_object(&mut doc, (0, 0), 1, 100.0, 100.0);
    add_object(&mut doc, (0, 0), 2, 120.0, 130.0);
    add_object(&mut doc, (1, 0), 3, 50.0, 50.0);
    add_spline(&mut doc, (0, 0), 20, 400.0, 50.0, 0.0, 200.0, 0, 0);
    let mut ed = Editor::default();
    ed.open(doc);
    ed
}

fn objects(ed: &Editor) -> usize {
    ed.doc.as_ref().unwrap().tiles.values().map(|t| t.tile.objects.len()).sum()
}

fn world(ed: &Editor, s: Sel) -> DVec2 {
    selection::origin_of(ed.doc.as_ref().unwrap(), s).unwrap().pos
}

#[test]
fn h_hides_roads_too_shift_h_isolates_and_unhide_brings_all_back() {
    let mut ed = editor();
    let (a, b, road) = (Sel::Object((0, 0), 1), Sel::Object((0, 0), 2), Sel::Spline((0, 0), 20));
    ed.set_selection(vec![a, road]);
    assert_eq!(ed.hide_selected(), 2);
    assert!(ed.view_marks.hidden.contains(&road), "a road is hidden as an object is");
    assert!(ed.passes_by(road) && ed.passes_by(a));
    assert!(ed.selection().is_empty());
    // (the view leaves it out: kept out of the merged mesh, not drawn)
    let mut x = FrameExtras::default();
    ed.hammer_extras(&mut x, &crate::camera::Camera::default(), 1.0);
    assert!(x.hidden_splines.contains(&road));
    assert_eq!(ed.show_hidden(), 2);
    assert!(ed.view_marks.hidden.is_empty());
    // isolate: everything but the selection
    ed.set_selection(vec![b]);
    assert_eq!(ed.hide_unselected(), 3, "objects 1 and 3 and the road");
    assert!(!ed.view_marks.hidden.contains(&b));
    assert!(ed.view_marks.hidden.contains(&road) && ed.view_marks.hidden.contains(&Sel::Object((1, 0), 3)));
    assert_eq!(ed.selection(), vec![b], "the selection stays");
    // (select all takes only what is in sight)
    ed.select_all();
    assert_eq!(ed.selection(), vec![b]);
    assert_eq!(ed.show_hidden(), 3);
    ed.select_all();
    assert_eq!(ed.selection().len(), 4);
    // nothing selected: nothing to isolate
    ed.select(None);
    assert_eq!(ed.hide_unselected(), 0);
}

#[test]
fn the_eye_of_a_row_hides_and_shows_it() {
    let mut ed = editor();
    let (a, b) = (Sel::Object((0, 0), 1), Sel::Object((0, 0), 2));
    ed.set_selection(vec![a, b]);
    assert!(!ed.toggle_hidden(&[a, b]));
    assert!(ed.view_marks.hidden.contains(&a) && ed.view_marks.hidden.contains(&b));
    assert!(ed.selection().is_empty(), "what is hidden is let go");
    // (one of them shown, then the two: partly hidden hides all, all hidden shows all)
    assert!(ed.toggle_hidden(&[a]));
    assert!(!ed.toggle_hidden(&[a, b]));
    assert!(ed.toggle_hidden(&[a, b]));
    assert!(ed.view_marks.hidden.is_empty());
}

#[test]
fn paste_special_makes_n_copies_an_offset_apart_in_one_step() {
    let mut ed = editor();
    let a = Sel::Object((0, 0), 1);
    ed.set_selection(vec![a]);
    let spec = ArraySpec { copies: 3, offset: DVec3::new(10.0, 5.0, 2.0), turn: 30.0, scale_step: 0.0, along_road: None };
    assert_eq!(ed.array_copies(&Library::default(), &spec), 3);
    assert_eq!(objects(&ed), 6);
    assert_eq!(ed.selection().len(), 4, "the original and its copies");
    let t = &ed.doc.as_ref().unwrap().tiles[&(0, 0)].tile;
    let copies: Vec<(f64, f64, f64, f64)> = t.objects.iter().skip(2).map(|o| (o.pos[0], o.pos[1], o.pos[2], o.rot[0])).collect();
    for (i, c) in copies.iter().enumerate() {
        let i = (i + 1) as f64;
        assert!((c.0 - (100.0 + 10.0 * i)).abs() < 1e-6 && (c.1 - (100.0 + 5.0 * i)).abs() < 1e-6, "{c:?}");
        assert!((c.2 - 2.0 * i).abs() < 1e-9, "lifted a step a copy");
        assert!((c.3 - 30.0 * i).abs() < 1e-6, "turned a step a copy");
    }
    ed.undo();
    assert_eq!(objects(&ed), 3, "one undo step takes all of them");
}

#[test]
fn paste_special_grows_each_copy_a_step() {
    let mut ed = editor();
    ed.set_selection(vec![Sel::Object((0, 0), 1)]);
    let spec = ArraySpec { copies: 2, offset: DVec3::new(10.0, 0.0, 0.0), scale_step: 0.5, ..Default::default() };
    assert_eq!(ed.array_copies(&Library::default(), &spec), 2);
    let sizes: Vec<f64> = ed.scale_requests.iter().map(|(_, f)| f.x).collect();
    assert_eq!(sizes, vec![1.5, 2.0], "the scaled types are made by the app (apply_scales)");
}

#[test]
fn paste_special_along_the_selected_road_follows_it() {
    let mut ed = editor();
    let (a, road) = (Sel::Object((0, 0), 1), Sel::Spline((0, 0), 20));
    // (the object 4 m east of the road's start: heading 0 is north)
    ed.doc.as_mut().unwrap().object_mut((0, 0), 1).unwrap().pos = [404.0, 60.0, 0.0];
    ed.set_selection(vec![a, road]);
    let spec = ArraySpec { copies: 3, along_road: Some(25.0), ..Default::default() };
    let (copied, places) = array_plan(ed.doc.as_ref().unwrap(), &ed.selection(), &spec);
    assert_eq!(copied, vec![a], "the road is followed, not copied");
    assert_eq!(places.len(), 3);
    for (i, p) in places.iter().enumerate() {
        let want = DVec2::new(404.0, 60.0 + 25.0 * (i + 1) as f64);
        assert!((p.centre - want).length() < 0.05, "{:?} vs {want:?}", p.centre);
        assert!(p.turn.abs() < 1e-6, "a straight road does not turn them");
    }
    assert_eq!(ed.array_copies(&Library::default(), &spec), 3);
    assert_eq!(objects(&ed), 6);
    // (past the road's end there is nowhere to go)
    let long = ArraySpec { copies: 50, along_road: Some(25.0), ..Default::default() };
    assert_eq!(array_plan(ed.doc.as_ref().unwrap(), &[a, road], &long).1.len(), 7, "up to its end: from 10 m along, every 25 m to 185 m");
}

#[test]
fn replace_keeps_where_it_stands_and_how_it_is_turned() {
    let mut ed = editor();
    {
        let o = ed.doc.as_mut().unwrap().object_mut((0, 0), 1).unwrap();
        o.rot = [33.0, 2.0, -1.0];
        o.pos[2] = 1.5;
    }
    ed.set_selection(vec![Sel::Object((0, 0), 1), Sel::Object((0, 0), 2)]);
    assert_eq!(ed.replace_with_asset("Sceneryobjects\\new.sco"), 2);
    let o = ed.doc.as_ref().unwrap().object((0, 0), 1).unwrap();
    assert_eq!(o.file, "Sceneryobjects\\new.sco");
    assert_eq!((o.pos, o.rot), ([100.0, 100.0, 1.5], [33.0, 2.0, -1.0]));
    assert!(ed.scale_requests.is_empty());
    ed.undo();
    assert_eq!(ed.doc.as_ref().unwrap().object((0, 0), 1).unwrap().file, "Sceneryobjects\\x.sco");
    // (a scaled copy: the new type is made the same size)
    ed.doc.as_mut().unwrap().object_mut((0, 0), 2).unwrap().file = "Sceneryobjects\\x_scaled_2000_2000_2000.sco".into();
    ed.set_selection(vec![Sel::Object((0, 0), 2)]);
    ed.replace_with_asset("Sceneryobjects\\new.sco");
    assert_eq!(ed.scale_requests, vec![(Sel::Object((0, 0), 2), DVec3::splat(2.0))]);
}

#[test]
fn randomize_stays_within_its_ranges_in_one_step() {
    let mut ed = editor();
    let sels = vec![Sel::Object((0, 0), 1), Sel::Object((0, 0), 2)];
    let before: Vec<DVec2> = sels.iter().map(|s| world(&ed, *s)).collect();
    ed.set_selection(sels.clone());
    let spec = RandomSpec { yaw: 20.0, scale: (1.0, 1.0), tilt: 5.0, jitter: 3.0, seed: 7 };
    assert_eq!(ed.randomize(&spec), 2);
    let doc = ed.doc.as_ref().unwrap();
    let mut turned = 0;
    for (s, b) in ed.selection().iter().zip(&before) {
        let Sel::Object(k, id) = *s else { panic!() };
        let o = doc.object(k, id).unwrap();
        let h = if o.rot[0] > 180.0 { o.rot[0] - 360.0 } else { o.rot[0] };
        assert!(h.abs() <= 20.0 + 1e-9 && o.rot[1].abs() <= 5.0 && o.rot[2].abs() <= 5.0, "{:?}", o.rot);
        turned += (h.abs() > 1e-9) as usize;
        let d = world(&ed, *s) - *b;
        assert!(d.x.abs() <= 3.0 + 1e-9 && d.y.abs() <= 3.0 + 1e-9);
    }
    assert!(turned > 0);
    ed.undo();
    assert_eq!(world(&ed, sels[0]), before[0]);
    assert_eq!(ed.doc.as_ref().unwrap().object((0, 0), 1).unwrap().rot, [0.0; 3]);
    // (sizes go to the scaled types)
    ed.set_selection(sels);
    ed.randomize(&RandomSpec { yaw: 0.0, scale: (0.5, 1.5), ..Default::default() });
    assert!(ed.scale_requests.iter().all(|(_, f)| f.x >= 0.5 && f.x <= 1.5));
}

#[test]
fn the_cordon_keeps_what_is_inside_its_box() {
    let mut c = Cordon::default();
    assert!(c.keeps(DVec2::new(1e6, 1e6)), "no cordon: everything");
    c.set(DVec2::new(150.0, 0.0), DVec2::new(50.0, 200.0));
    assert!(c.active());
    assert_eq!((c.min, c.max), (DVec2::new(50.0, 0.0), DVec2::new(150.0, 200.0)));
    assert!(c.keeps(DVec2::new(100.0, 100.0)) && c.keeps(DVec2::new(50.0, 0.0)));
    assert!(!c.keeps(DVec2::new(151.0, 100.0)) && !c.keeps(DVec2::new(100.0, -1.0)));
    assert!(c.keeps_tile((0, 0)) && !c.whole_tile((0, 0)));
    assert!(!c.keeps_tile((1, 0)) && !c.keeps_tile((0, -1)));
    let live = c.live_tiles([(0, 0), (1, 0)].into_iter(), None);
    assert_eq!(live, [(0, 0)].into_iter().collect());
    // (only the tiles streamed in are looked at)
    let streamed: HashSet<TileKey> = [(1, 0)].into_iter().collect();
    assert!(c.live_tiles([(0, 0), (1, 0)].into_iter(), Some(&streamed)).is_empty());
    c.on = false;
    assert!(c.keeps(DVec2::new(1e6, 0.0)) && c.keeps_tile((5, 5)));
    let mut tiny = Cordon::default();
    tiny.set(DVec2::ZERO, DVec2::new(0.1, 10.0));
    assert!(!tiny.active(), "a box with no width is not put in force");
}

#[test]
fn outside_the_cordon_nothing_is_picked_or_drawn() {
    let mut ed = editor();
    let (a, b, far, road) = (Sel::Object((0, 0), 1), Sel::Object((0, 0), 2), Sel::Object((1, 0), 3), Sel::Spline((0, 0), 20));
    ed.set_selection(vec![a, b]);
    assert!(ed.cordon_to_selection());
    let c = ed.hammer.cordon;
    assert!(c.active() && c.keeps(DVec2::new(110.0, 115.0)));
    assert!(!ed.passes_by(a) && !ed.passes_by(b));
    assert!(ed.passes_by(far) && ed.passes_by(road));
    ed.select_all();
    assert_eq!(ed.selection().len(), 2);
    let mut x = FrameExtras::default();
    ed.hammer_extras(&mut x, &crate::camera::Camera::default(), 1.0);
    assert!(x.hidden_splines.contains(&road), "the road across the edge tile is left out");
    assert!(!x.resized.iter().any(|(s, _)| *s == a || *s == b));
    // drawn by two clicks
    ed.hammer.cordon = Cordon::default();
    ed.draw_cordon();
    assert!(ed.cordon_drawing());
    ed.cursor = Some(DVec3::new(390.0, 40.0, 0.0));
    assert!(ed.cordon_press());
    ed.cursor = Some(DVec3::new(410.0, 300.0, 0.0));
    assert!(ed.cordon_press());
    assert!(!ed.cordon_drawing() && ed.hammer.cordon.active());
    assert!(!ed.passes_by(road) && ed.passes_by(a));
    // (a drag does it too; the map itself is not touched)
    ed.draw_cordon();
    ed.cursor = Some(DVec3::new(90.0, 90.0, 0.0));
    ed.cordon_press();
    ed.cursor = Some(DVec3::new(420.0, 260.0, 0.0));
    assert!(ed.cordon_release(true));
    assert!(!ed.passes_by(a) && ed.passes_by(far));
    assert!(!ed.passes_by(road), "its end is inside");
    assert!(!ed.history.can_undo());
}

#[test]
fn selection_sets_are_kept_and_recalled() {
    let mut ed = editor();
    let (a, b, c) = (Sel::Object((0, 0), 1), Sel::Object((0, 0), 2), Sel::Object((1, 0), 3));
    ed.set_selection(vec![a, b]);
    assert_eq!(ed.save_selection_set(), Some(0));
    ed.set_selection(vec![c]);
    assert_eq!(ed.save_selection_set(), Some(1));
    assert_ne!(ed.hammer.sets[0].0, ed.hammer.sets[1].0);
    assert_eq!(ed.recall_selection_set(0, false), 2);
    assert_eq!(ed.selection(), vec![a, b]);
    assert_eq!(ed.recall_selection_set(1, true), 1);
    assert_eq!(ed.selection(), vec![a, b, c]);
    // (one deleted since is left out)
    ed.set_selection(vec![b]);
    ed.delete_selected();
    assert_eq!(ed.recall_selection_set(0, false), 1);
    ed.select(None);
    assert_eq!(ed.save_selection_set(), None);
}
