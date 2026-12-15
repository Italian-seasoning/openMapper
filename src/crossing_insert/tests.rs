use super::*;
use crate::assets::SplineModel;
use crate::crossing_edit::Sheet;
use crate::selection::tests::{add_spline, flat_map};
use omsi_scenery::{PathDef, Spline, SplineProfile, SplineProfilePoint};

/// A street: two lanes of 3 m, one each way, a kerb 15 cm high and a footway of 3 m each side
/// with a footpath along it.
fn street() -> SplineModel {
    let lane = |x: f32, kind: i32, direction: i32, width: f32| PathDef { kind, start: [x, 0.0, 0.0], width, direction, ..Default::default() };
    let pt = |x: f32, z: f32| SplineProfilePoint { x, z, v_scale: 0.2, ..Default::default() };
    SplineModel {
        def: Spline {
            profiles: vec![
                SplineProfile { texture: 0, points: vec![pt(-3.0, 0.0), pt(3.0, 0.0)] },
                SplineProfile { texture: 0, points: vec![pt(3.0, 0.0), pt(3.0, 0.15), pt(6.0, 0.15)] },
                SplineProfile { texture: 0, points: vec![pt(-6.0, 0.15), pt(-3.0, 0.15), pt(-3.0, 0.0)] },
            ],
            paths: vec![lane(1.5, 0, 0, 3.0), lane(-1.5, 0, 1, 3.0), lane(4.5, 1, 2, 2.0), lane(-4.5, 1, 2, 2.0)],
            ..Default::default()
        },
        materials: Vec::new(),
        half_width: 6.0,
    }
}

/// An editor with a street running north from (100, 20) for 160 m, its road type loaded.
fn setup(name: &str) -> (Editor, Assets, std::path::PathBuf) {
    let roots = crate::doc::tests::scratch(name);
    let content = roots.content.clone();
    std::fs::create_dir_all(content.join("Sceneryobjects")).unwrap();
    let mut assets = Assets::new(roots.omsi.clone(), content.clone());
    assets.splines.insert("splines\\road.sli".into(), crate::assets::Slot::Ready(std::sync::Arc::new(street())));
    let mut doc = flat_map(1);
    doc.dir = content.join("maps").join(name);
    add_spline(&mut doc, (0, 0), 3, 100.0, 20.0, 0.0, 160.0, 0, 0);
    let mut ed = Editor::default();
    ed.content_dir = Some(content.clone());
    ed.follow_ground = false;
    ed.open(doc);
    (ed, assets, content)
}

/// The plate on the map: its IDCode, where it stands, and its object file read as the crossing
/// editor reads it.
fn plate(ed: &Editor, content: &std::path::Path) -> Option<(i64, DVec3, f64, String)> {
    let doc = ed.doc.as_ref().unwrap();
    let (k, o) = doc.tiles.iter().find_map(|(k, t)| t.tile.objects.iter().find(|o| crate::editor::is_own_junction(&o.file)).map(|o| (*k, o)))?;
    let text = omsi_cfg::decode_text(&std::fs::read(omsi_cfg::resolve_path(content, &o.file)).unwrap());
    let at = tile_origin(k) + DVec2::new(o.pos[0], o.pos[1]);
    Some((o.id, DVec3::new(at.x, at.y, o.pos[2]), o.rot[0], text))
}

/// The paths of the plate on the map: (start, end, kind, light).
fn world_paths(at: DVec3, rot: f64, text: &str) -> Vec<(DVec2, DVec2, i32, Option<i32>)> {
    let sheet = Sheet::parse(text);
    let on_map = |p: DVec3| at.truncate() + crate::selection::turn_point(p.truncate(), DVec2::ZERO, rot);
    sheet.crossing.paths.iter().map(|p| (on_map(p.start()), on_map(p.end()), p.kind(), p.light)).collect()
}

fn near(a: DVec2, b: DVec2) -> bool {
    (a - b).length() < 0.05
}

/// A click on a road cuts a crossing into it, one undo step: the road ends on both sides of a
/// gap of [`GAP`] m, the plate between has the road's lanes through it from the road's lane
/// ends to the road's lane ends (the game links them there), a footpath across them and the
/// footways on along both sides.
#[test]
fn a_crossing_goes_into_a_road_keeping_it_linked() {
    let (mut ed, mut assets, content) = setup("crossing-insert");
    ed.set_tool(crate::editor::Tool::Roads);
    ed.insert_crossing.on = true;
    ed.cursor = Some(DVec3::new(100.5, 100.0, 0.0));
    ed.insert_crossing_click(&mut assets);
    let doc = ed.doc.as_ref().unwrap();
    let splines: Vec<_> = doc.tiles[&(0, 0)].tile.splines.iter().filter(|s| !s.deleted).cloned().collect();
    assert_eq!(splines.len(), 2);
    let ends: Vec<DVec2> = splines.iter().flat_map(|s| {
        let c = omsi_geometry::SplineCurve::from_map(s, DVec2::ZERO);
        [c.point_at(0.0).truncate(), c.point_at(s.length).truncate()]
    }).collect();
    assert!(ends.iter().any(|e| near(*e, DVec2::new(100.0, 97.0))) && ends.iter().any(|e| near(*e, DVec2::new(100.0, 103.0))), "{ends:?}");
    let (_, at, rot, text) = plate(&ed, &content).expect("a plate in the gap");
    assert!(text.contains(" piece=1"), "{text}");
    assert!(!text.contains("[traffic_light]"));
    let paths = world_paths(at, rot, &text);
    // the road's lanes go on through it: every lane end of the road at the gap is a path's end
    for y in [97.0, 103.0] {
        for x in [98.5, 101.5] {
            let p = DVec2::new(x, y);
            assert!(paths.iter().any(|q| q.2 == 0 && (near(q.0, p) || near(q.1, p))), "no lane through from {p:?}: {paths:?}");
        }
    }
    // a footpath across the roadway in the middle (the people on it stop the cars)
    assert!(paths.iter().any(|q| q.2 == 1 && (q.0.y - 100.0).abs() < 0.1 && (q.1.y - 100.0).abs() < 0.1 && (q.0.x - q.1.x).abs() > 6.0), "{paths:?}");
    // and the footways along both sides, from the road's footpaths to the road's footpaths
    for x in [95.5, 104.5] {
        let (a, b) = (DVec2::new(x, 97.0), DVec2::new(x, 103.0));
        assert!(paths.iter().any(|q| q.2 == 1 && ((near(q.0, a) && near(q.1, b)) || (near(q.0, b) && near(q.1, a)))), "no footway along x = {x}: {paths:?}");
    }
    // (one undo: the road whole again)
    ed.undo();
    let doc = ed.doc.as_ref().unwrap();
    assert_eq!(doc.tiles[&(0, 0)].tile.splines.iter().filter(|s| !s.deleted).count(), 1);
    assert!(plate(&ed, &content).is_none());
}

/// With lights on request: the vehicles' lanes wait at light 0, the footpath across at light 1,
/// the clock holds until somebody asks, and heads stand for both directions and on both kerbs,
/// bound to the plate. Taken out again, the plate and its heads go and the road is joined
/// across the gap.
#[test]
fn a_crossing_with_lights_and_taken_out_again() {
    let (mut ed, mut assets, content) = setup("crossing-insert-lights");
    ed.insert_crossing.lights = true;
    let piece = ed.insert_crossing_at(&mut assets, (0, 0), 3, 80.0).expect("put in");
    let (_, at, rot, text) = plate(&ed, &content).unwrap();
    assert!(text.contains("plan=request/"), "{text}");
    assert!(text.contains("[traffic_light_stop]\n1\n") || text.contains("[traffic_light_stop]\r\n1\r\n"), "{text}");
    let paths = world_paths(at, rot, &text);
    assert!(paths.iter().filter(|q| q.2 == 0).all(|q| q.3.is_none() || q.3 == Some(0)));
    assert_eq!(paths.iter().filter(|q| q.2 == 0 && q.3 == Some(0)).count(), 2, "a light on each lane coming in: {paths:?}");
    assert_eq!(paths.iter().filter(|q| q.2 == 1 && q.3 == Some(1)).count(), 1, "the crossing's own piece: {paths:?}");
    let doc = ed.doc.as_ref().unwrap();
    let heads: Vec<_> = doc.tiles.values().flat_map(|t| t.tile.objects.iter()).filter(|o| o.var_parent == Some(piece) && !o.extra.is_empty()).collect();
    assert_eq!(heads.iter().filter(|o| o.file.ends_with("Ampel_Kfz_1.sco") && o.extra[0] == "0").count(), 2, "{heads:?}");
    assert_eq!(heads.iter().filter(|o| o.file.ends_with("Ampel_Mensch_1.sco") && o.extra[0] == "1").count(), 2, "{heads:?}");
    // the program the check finds nothing wrong with
    let sheet = Sheet::parse(&text);
    let streams = crate::signal_conflicts::object_streams(&sheet.crossing);
    let found = crate::signal_conflicts::check(&sheet.crossing, &streams, &crate::signal_conflicts::conflicts(&streams));
    assert!(found.is_empty(), "{:?}", found.iter().map(|f| crate::signal_conflicts::describe(f, &streams)).collect::<Vec<_>>());
    // taken out: made again with no crossing, one undo step
    ed.set_junction_options(piece, crate::junction::Options::default());
    ed.tick(&mut assets, 0.0, false);
    assert!(plate(&ed, &content).is_none());
    let doc = ed.doc.as_ref().unwrap();
    assert!(!doc.tiles.values().flat_map(|t| t.tile.objects.iter()).any(|o| o.var_parent == Some(piece)));
    let splines: Vec<_> = doc.tiles[&(0, 0)].tile.splines.iter().filter(|s| !s.deleted).cloned().collect();
    // (the gap bridged by pieces of the road's type, linked from the one road to the other)
    let bridge: Vec<_> = splines.iter().filter(|s| s.length < GAP + 0.05).collect();
    assert!(!bridge.is_empty(), "a piece across the gap: {splines:?}");
    assert!((bridge.iter().map(|s| s.length).sum::<f64>() - GAP).abs() < 0.05, "{bridge:?}");
    assert!(bridge.iter().all(|s| s.prev_id != 0 && s.next_id != 0), "joined at both ends: {bridge:?}");
    assert!(splines.iter().filter(|s| s.length > GAP).all(|s| bridge.iter().any(|b| b.id == s.prev_id || b.id == s.next_id)), "both roads joined to it: {splines:?}");
    ed.undo();
    assert!(plate(&ed, &content).is_some());
}

/// A crossroads with a plan of its own: each way waits at its group's light, the zebra
/// crossing's footpath at the pedestrians', and every group has its heads.
#[test]
fn a_junction_with_a_plan_binds_its_ways_and_heads_to_the_plans_lights() {
    let (mut ed, mut assets, content) = setup("junction-plan");
    let doc = ed.doc.as_mut().unwrap();
    doc.tiles.get_mut(&(0, 0)).unwrap().tile.splines.clear();
    // four roads out of (100, 100), each starting 12 m out
    for (id, (x, y, h)) in [(100.0, 112.0, 0.0), (112.0, 100.0, 90.0), (100.0, 88.0, 180.0), (88.0, 100.0, 270.0)].into_iter().enumerate() {
        add_spline(doc, (0, 0), 10 + id as i64, x, y, h, 50.0, 0, 0);
    }
    let arms: Vec<crate::junction::Arm> = (0..4).map(|i| crate::junction::Arm { key: (0, 0), id: 10 + i, at_end: false }).collect();
    let layout = Layout { outs: vec![0.0, 90.0, 180.0, 270.0], ways: None, walks: vec![(0, 7.0)], left_hand: false };
    let plan = crate::signal_plan::propose(&layout).unwrap();
    let opts = crate::junction::Options { lights: true, crossings: vec![0.0], plan: Some(plan.clone()), ..Default::default() };
    let id = crate::junction::make_with(doc, &mut assets, &content, None, DVec3::new(100.0, 100.0, 0.0), &arms, &opts).unwrap();
    let (_, at, rot, text) = plate(&ed, &content).unwrap();
    assert_eq!(crate::junction::Options::parse(&text).plan, Some(plan.clone()), "{text}");
    let built = crate::signal_plan::build(&plan, &layout).unwrap();
    assert_eq!(text.matches("[traffic_light]").count(), built.groups.len());
    let paths = world_paths(at, rot, &text);
    // every way coming in waits at a light, the main road's (north-south) at light 0, the
    // side roads' at light 1
    for q in paths.iter().filter(|q| q.2 == 0 && q.3.is_some()) {
        let from_main = (q.0.x - 100.0).abs() < 3.0;
        assert_eq!(q.3, Some(if from_main { 0 } else { 1 }), "{q:?}");
    }
    assert_eq!(paths.iter().filter(|q| q.2 == 0 && q.3.is_some()).count(), 12, "{paths:?}");
    let walk = built.walk_light(0).unwrap() as i32;
    assert_eq!(paths.iter().filter(|q| q.2 == 1 && q.3 == Some(walk)).count(), 1);
    let doc = ed.doc.as_ref().unwrap();
    let heads: Vec<_> = doc.tiles.values().flat_map(|t| t.tile.objects.iter()).filter(|o| o.var_parent == Some(id) && !o.extra.is_empty()).collect();
    assert_eq!(heads.iter().filter(|o| o.file.ends_with("Ampel_Kfz_1.sco")).count(), 4);
    assert_eq!(heads.iter().filter(|o| o.file.ends_with("Ampel_Mensch_1.sco") && o.extra[0] == walk.to_string()).count(), 2);
    // (and the plan's program is the one the file runs)
    let sheet = Sheet::parse(&text);
    assert_eq!(sheet.crossing.lights, built.program().lights);
}
