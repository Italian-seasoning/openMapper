use super::*;

/// The ids of every command of the search.
fn ids() -> Vec<&'static str> {
    crate::ui_palette::catalogue().iter().map(|c| c.id).collect()
}

/// The default bar is today's: every one of its buttons is a command, each once.
#[test]
fn the_default_bar_is_made_of_commands() {
    let all = ids();
    let mut seen = Vec::new();
    for i in default_items() {
        if let Item::Command { id, .. } = i {
            assert!(all.contains(&id.as_str()), "{id} is no command");
            assert!(!seen.contains(&id), "{id} twice");
            seen.push(id);
        }
    }
    assert_eq!(seen.len(), 4 + 2 + 8 + 7 + 3 + 1);
    assert_eq!(default_items().iter().filter(|i| **i == Item::Spacer).count(), 1);
}

/// What the settings keep the commands by names one command each. (The ids are the
/// English names written in the list, not `tr`'s answer: the same in every language. The
/// language is not switched here: other tests run alongside read it.)
#[test]
fn command_ids_are_unique() {
    let mut sorted = ids();
    sorted.sort();
    let twice: Vec<_> = sorted.windows(2).filter(|w| w[0] == w[1]).map(|w| w[0]).collect();
    assert!(twice.is_empty(), "{twice:?}");
    for id in ["Save", "key:look_down", "lang:Русский", "Move handles"] {
        assert!(sorted.contains(&id), "{id}");
    }
}

/// Every menu has its commands, and the keys' own are last.
#[test]
fn commands_have_categories() {
    use crate::ui_palette::Cat;
    let all = crate::ui_palette::catalogue();
    for cat in Cat::ALL {
        assert!(all.iter().any(|c| c.cat == cat), "{cat:?} is empty");
    }
    let cat = |id: &str| all.iter().find(|c| c.id == id).map(|c| c.cat);
    assert_eq!(cat("Save"), Some(Cat::File));
    assert_eq!(cat("Toolbox…"), Some(Cat::Edit));
    assert_eq!(cat("Spline editor…"), Some(Cat::Tools));
    assert_eq!(cat("Hide trees"), Some(Cat::View));
    assert_eq!(cat("lang:Deutsch"), Some(Cat::Language));
    assert_eq!(cat("key:look_down"), Some(Cat::Keys));
}

/// Kept in the settings and read back; settings from before Quick Actions show today's bar.
#[test]
fn layouts_are_saved_and_read_back() {
    let mut q = QuickBar::default();
    assert!(q.is_default());
    q.add("Export map for sharing…", None);
    q.add_layout("Roads".into());
    q.remove(0);
    q.layout_mut().text = true;
    let p = crate::install::Prefs { quick: q.clone(), ..Default::default() };
    let back: crate::install::Prefs = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.quick, q);
    assert_eq!(back.quick.active, 1);
    assert_eq!(back.quick.layouts[1].name, "Roads");
    assert!(back.quick.current().text);
    // (the first layout kept the export, the second lost New map)
    assert!(back.quick.layouts[0].items.as_ref().unwrap().contains(&Item::command("Export map for sharing…")));
    assert_eq!(back.quick.items()[0], Item::command("Open map…"));
    let old: crate::install::Prefs = serde_json::from_str(r#"{"language":"en"}"#).unwrap();
    assert_eq!(old.quick.items(), default_items());
    assert!(old.quick.is_default());
}

/// The file says what each place is in words (a person may read or mend it).
#[test]
fn the_saved_form_is_readable() {
    let items = vec![Item::command("Save"), Item::Separator, Item::Group { name: "Map".into(), items: vec!["Check map…".into()] }, Item::Spacer, Item::Command { id: "Undo".into(), text: true }];
    let s = serde_json::to_string(&items).unwrap();
    assert_eq!(s, r#"[{"kind":"command","id":"Save"},{"kind":"separator"},{"kind":"group","name":"Map","items":["Check map…"]},{"kind":"spacer"},{"kind":"command","id":"Undo","text":true}]"#);
    let back: Vec<Item> = serde_json::from_str(&s).unwrap();
    assert_eq!(back, items);
}

/// A command no longer there (renamed in a later version, or the file mended badly) is
/// kept in the settings rather than dropped with the rest.
#[test]
fn unknown_commands_do_not_spoil_the_layout() {
    let q: QuickBar = serde_json::from_str(r#"{"layouts":[{"name":"","items":[{"kind":"command","id":"No such"},{"kind":"command","id":"Save"}]}]}"#).unwrap();
    assert_eq!(q.items().len(), 2);
    assert!(q.contains("Save"));
    // (a layout that is not there shows the last one)
    let q = QuickBar { active: 9, ..q };
    assert_eq!(q.current().items.unwrap().len(), 2);
}

#[test]
fn commands_are_added_before_the_right_end_once() {
    let mut q = QuickBar::default();
    q.add("Check map…", None);
    q.add("Check map…", None);
    let items = q.items();
    let at = items.iter().position(|i| *i == Item::command("Check map…")).unwrap();
    assert_eq!(items[at + 1], Item::Spacer);
    assert_eq!(items.iter().filter(|i| **i == Item::command("Check map…")).count(), 1);
    assert!(!q.is_default());
    q.reset();
    assert!(q.is_default());
    assert!(!q.contains("Check map…"));
    // a second space is not added
    let n = q.items().len();
    q.add_item(Item::Spacer);
    assert_eq!(q.items().len(), n);
}

#[test]
fn groups_take_commands_and_give_them_back() {
    let mut q = QuickBar::default();
    let g = q.add_item(Item::Group { name: "Windows".into(), items: vec![] });
    q.add("Check map…", Some(g));
    q.add("Check map…", Some(g));
    let undo = q.items().iter().position(|i| *i == Item::command("Undo")).unwrap();
    q.put_in_group(undo, g);
    let items = q.items();
    let g = items.iter().position(|i| matches!(i, Item::Group { .. })).unwrap();
    assert_eq!(items[g], Item::Group { name: "Windows".into(), items: vec!["Check map…".into(), "Undo".into()] });
    assert!(q.contains("Undo"));
    q.out_of_group(g, 1);
    let items = q.items();
    assert_eq!(items[g + 1], Item::command("Undo"));
    assert_eq!(items[g], Item::Group { name: "Windows".into(), items: vec!["Check map…".into()] });
}

#[test]
fn shift_moves_before_the_target() {
    let mut v = vec![0, 1, 2, 3];
    shift(&mut v, 0, 2);
    assert_eq!(v, [1, 0, 2, 3]);
    shift(&mut v, 3, 0);
    assert_eq!(v, [3, 1, 0, 2]);
    shift(&mut v, 1, 4);
    assert_eq!(v, [3, 0, 2, 1]);
    shift(&mut v, 9, 0);
    assert_eq!(v, [3, 0, 2, 1]);
}

#[test]
fn layouts_are_added_and_removed_but_one_stays() {
    let mut q = QuickBar::default();
    q.add_layout("Paint".into());
    assert_eq!(q.layouts.len(), 2);
    assert_eq!(q.current().name, "Paint");
    q.remove_layout();
    q.remove_layout();
    assert_eq!(q.layouts.len(), 1);
    assert_eq!(q.active, 0);
}
