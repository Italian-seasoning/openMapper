//! The top bar's Quick Actions: which commands sit in it, in what order, with separators,
//! groups (a button that opens a menu of commands) and a space that sends the rest to the
//! right end. Any command of the command search can be one (`ui_palette::Command::id`).
//! Kept in the settings as named layouts; the drawing is `ui::quick_bar`, the editing
//! `ui::quick_dialog`.

use serde::{Deserialize, Serialize};

#[cfg(test)]
mod tests;

/// One place in the bar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Item {
    /// A command by its id; `text`: its name is shown by its icon even when the layout
    /// shows icons only (Test drive is, as it always was).
    Command {
        id: String,
        #[serde(default, skip_serializing_if = "is_false")]
        text: bool,
    },
    Separator,
    /// What comes after it stands at the bar's right end, by the command search.
    Spacer,
    /// Commands behind one button that opens their menu.
    Group { name: String, items: Vec<String> },
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Item {
    pub fn command(id: &str) -> Item {
        Item::Command { id: id.to_string(), text: false }
    }
}

/// A set of buttons kept under a name.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// "" for the first one: shown as "Standard" in the language chosen.
    #[serde(default)]
    pub name: String,
    /// None: the default buttons. Kept as None until the layout is changed, so a later
    /// version's default reaches those who never changed theirs.
    #[serde(default)]
    pub items: Option<Vec<Item>>,
    /// Every button shows its name by its icon.
    #[serde(default)]
    pub text: bool,
}

/// The settings' layouts and which one the bar shows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct QuickBar {
    #[serde(default = "first_layouts")]
    pub layouts: Vec<Layout>,
    #[serde(default)]
    pub active: usize,
}

fn first_layouts() -> Vec<Layout> {
    vec![Layout::default()]
}

impl Default for QuickBar {
    fn default() -> Self {
        QuickBar { layouts: first_layouts(), active: 0 }
    }
}

/// The bar a layout starts from, in groups: New, Open, Save, Import | Undo, Redo | the
/// tools, in the order of their keys | what works on what is there: the handles, snapping,
/// the ruler and the knife | the tile grid, Hide trees, Assets, and Test drive at the right
/// end.
pub fn default_items() -> Vec<Item> {
    let mut v: Vec<Item> = ["New map…", "Open map…", "Save", "Import assets…"].into_iter().map(Item::command).collect();
    v.push(Item::Separator);
    v.extend(["Undo", "Redo"].map(Item::command));
    v.push(Item::Separator);
    v.extend(["Select", "Roads", "Objects", "Game logic", "Traffic rules", "Terrain", "Paint", "Tiles"].map(Item::command));
    v.push(Item::Separator);
    v.extend(["Move handles", "Rotate handles", "Scale handles", "Snap vertex to vertex", "Snap edge to edge", "Ruler", "Knife: cut roads"].map(Item::command));
    v.push(Item::Separator);
    v.extend(["Tile grid", "Hide trees", "Assets"].map(Item::command));
    v.push(Item::Spacer);
    v.push(Item::Command { id: TEST_DRIVE.to_string(), text: true });
    v
}

/// The command that is the bar's Test drive button (its label and icon change while a
/// session runs, and its right-click offers where to start).
pub const TEST_DRIVE: &str = "Test drive in openOMSI";

/// Moves `from` to stand before what was at `to` (`to` may be the length: the end).
pub fn shift<T>(v: &mut Vec<T>, from: usize, to: usize) {
    if from >= v.len() {
        return;
    }
    let to = to.min(v.len());
    let item = v.remove(from);
    let to = if to > from { to - 1 } else { to };
    v.insert(to, item);
}

impl QuickBar {
    fn index(&self) -> usize {
        self.active.min(self.layouts.len().saturating_sub(1))
    }

    /// The layout shown (a default one if the settings had none).
    pub fn current(&self) -> Layout {
        self.layouts.get(self.index()).cloned().unwrap_or_default()
    }

    /// The buttons shown.
    pub fn items(&self) -> Vec<Item> {
        self.current().items.unwrap_or_else(default_items)
    }

    /// The layout shown, to change.
    pub fn layout_mut(&mut self) -> &mut Layout {
        if self.layouts.is_empty() {
            self.layouts.push(Layout::default());
        }
        let i = self.index();
        self.active = i;
        &mut self.layouts[i]
    }

    /// Its buttons to change (the default ones become its own).
    pub fn edit(&mut self) -> &mut Vec<Item> {
        self.layout_mut().items.get_or_insert_with(default_items)
    }

    /// Whether the layout's buttons are the default ones.
    pub fn is_default(&self) -> bool {
        let l = self.current();
        !l.text && l.items.as_ref().is_none_or(|v| *v == default_items())
    }

    pub fn reset(&mut self) {
        let l = self.layout_mut();
        l.items = None;
        l.text = false;
    }

    /// Whether the command is in the bar, by itself or in a group.
    pub fn contains(&self, id: &str) -> bool {
        self.items().iter().any(|i| match i {
            Item::Command { id: c, .. } => c == id,
            Item::Group { items, .. } => items.iter().any(|c| c == id),
            _ => false,
        })
    }

    /// Where the left part ends: what is added lands there, by the "+" (before the space
    /// that sends the rest right).
    fn left_end(items: &[Item]) -> usize {
        items.iter().position(|i| *i == Item::Spacer).unwrap_or(items.len())
    }

    /// Adds a command at the end of the left part, or to the end of the group at `group`.
    /// A command already there (in the bar or, for the bar, in a group) is not added twice.
    pub fn add(&mut self, id: &str, group: Option<usize>) {
        let in_bar = self.contains(id);
        let items = self.edit();
        if let Some(Some(Item::Group { items: g, .. })) = group.map(|i| items.get_mut(i)) {
            if !g.iter().any(|c| c == id) {
                g.push(id.to_string());
            }
            return;
        }
        if in_bar {
            return;
        }
        let at = Self::left_end(items);
        items.insert(at, Item::command(id));
    }

    /// Adds a separator, a group or the space at the end of the left part; returns where.
    pub fn add_item(&mut self, item: Item) -> usize {
        let items = self.edit();
        // (one space only: a second would have nothing to send anywhere)
        if item == Item::Spacer {
            if let Some(i) = items.iter().position(|i| *i == Item::Spacer) {
                return i;
            }
            items.push(Item::Spacer);
            return items.len() - 1;
        }
        let at = Self::left_end(items);
        items.insert(at, item);
        at
    }

    /// Takes a command off the bar, by itself and out of every group.
    pub fn remove_command(&mut self, id: &str) {
        let items = self.edit();
        items.retain(|i| !matches!(i, Item::Command { id: c, .. } if c == id));
        for i in items.iter_mut() {
            if let Item::Group { items: g, .. } = i {
                g.retain(|c| c != id);
            }
        }
    }

    pub fn remove(&mut self, at: usize) {
        let items = self.edit();
        if at < items.len() {
            items.remove(at);
        }
    }

    /// Puts the command at `at` in the group at `group`, at its end.
    pub fn put_in_group(&mut self, at: usize, group: usize) {
        let items = self.edit();
        let Some(Item::Command { id, .. }) = items.get(at).cloned() else { return };
        let Some(Item::Group { items: g, .. }) = items.get_mut(group) else { return };
        if !g.contains(&id) {
            g.push(id);
        }
        items.remove(at);
    }

    /// Takes the command at `at` out of the group at `group` and puts it after the group.
    pub fn out_of_group(&mut self, group: usize, at: usize) {
        let items = self.edit();
        let Some(Item::Group { items: g, .. }) = items.get_mut(group) else { return };
        if at >= g.len() {
            return;
        }
        let id = g.remove(at);
        if !items.iter().any(|i| matches!(i, Item::Command { id: c, .. } if *c == id)) {
            items.insert(group + 1, Item::Command { id, text: false });
        }
    }

    /// A new layout with the buttons of the one shown, shown from now on.
    pub fn add_layout(&mut self, name: String) {
        let mut l = self.current();
        l.name = name;
        self.layouts.push(l);
        self.active = self.layouts.len() - 1;
    }

    /// Deletes the layout shown; the last one is kept.
    pub fn remove_layout(&mut self) {
        if self.layouts.len() > 1 {
            let i = self.index();
            self.layouts.remove(i);
            self.active = i.saturating_sub(1);
        }
    }
}
