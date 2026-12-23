//! Multi-select (FB-18): Shift selects a range and ⌘ adds or removes one,
//! in the scenes of a column, the layers of a scene, the playlists and the
//! Elements library, one list at a time. Each list has its batch actions,
//! sent as one `batch` command so they undo as one step.

use egui::{Modifiers, RichText};
use phos_core::Snapshot;
use phos_core::command::{Command, Ref};
use phos_core::ids::{EntryId, ItemId, SceneId, ScreenId, SectionId, SourceId};
use phos_core::model::{Project, SceneItem};
use phos_render::thread::EditTarget;

use super::{Workspace, item_update, text_style};
use crate::i18n::{t, tf};
use crate::theme::palette;

/// The rows picked in one list, and the one a Shift range starts from.
#[derive(Clone, Debug)]
pub(crate) struct Picked<T> {
    pub(crate) ids: Vec<T>,
    anchor: Option<T>,
}

impl<T> Default for Picked<T> {
    fn default() -> Self {
        Self {
            ids: Vec::new(),
            anchor: None,
        }
    }
}

impl<T: Copy + PartialEq> Picked<T> {
    /// A click on `id` in a list showing `order`. ⌘ adds or removes it,
    /// Shift picks the rows from the last one clicked to it; a plain click
    /// picks it alone and returns true, so the list does what a click does.
    pub(crate) fn click(&mut self, id: T, order: &[T], modifiers: Modifiers) -> bool {
        if modifiers.command {
            if let Some(at) = self.ids.iter().position(|i| *i == id) {
                self.ids.remove(at);
            } else {
                self.ids.push(id);
            }
            self.anchor = Some(id);
            false
        } else if modifiers.shift {
            let from = self.anchor.and_then(|a| order.iter().position(|i| *i == a));
            match (from, order.iter().position(|i| *i == id)) {
                (Some(a), Some(b)) => {
                    let (lo, hi) = (a.min(b), a.max(b));
                    self.ids = order[lo..=hi].to_vec();
                }
                _ => {
                    self.ids = vec![id];
                    self.anchor = Some(id);
                }
            }
            false
        } else {
            self.ids = vec![id];
            self.anchor = Some(id);
            true
        }
    }

    pub(crate) fn contains(&self, id: T) -> bool {
        self.ids.contains(&id)
    }

    /// More than one row: the batch actions apply.
    pub(crate) fn many(&self) -> bool {
        self.ids.len() > 1
    }

    pub(crate) fn clear(&mut self) {
        self.ids.clear();
        self.anchor = None;
    }

    /// Picks exactly `ids`; a Shift range starts from the last.
    pub(crate) fn set(&mut self, ids: Vec<T>) {
        self.anchor = ids.last().copied();
        self.ids = ids;
    }

    /// The picked rows still in `order`, in its order.
    pub(crate) fn in_order(&self, order: &[T]) -> Vec<T> {
        order
            .iter()
            .copied()
            .filter(|i| self.contains(*i))
            .collect()
    }
}

/// The list a pick is in; picking in one clears the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum List {
    Scenes,
    Layers,
    Songs,
    Passages,
    Elements,
}

/// What is picked, in one list at a time.
#[derive(Debug, Default)]
pub(crate) struct Picks {
    /// Scenes, in one column.
    pub(crate) scenes: Picked<SceneId>,
    pub(crate) scenes_on: Option<ScreenId>,
    /// Layers, of one scene on one screen or of one slide (FB-62).
    pub(crate) layers: Picked<ItemId>,
    pub(crate) layers_of: Option<EditTarget>,
    pub(crate) songs: Picked<EntryId>,
    pub(crate) passages: Picked<EntryId>,
    pub(crate) elements: Picked<SourceId>,
}

impl Picks {
    /// Clears every list but `keep`.
    pub(crate) fn only(&mut self, keep: List) {
        if keep != List::Scenes {
            self.scenes.clear();
        }
        if keep != List::Layers {
            self.layers.clear();
        }
        if keep != List::Songs {
            self.songs.clear();
        }
        if keep != List::Passages {
            self.passages.clear();
        }
        if keep != List::Elements {
            self.elements.clear();
        }
    }

    /// A click on a scene in `screen`'s column; true for a plain click.
    pub(crate) fn click_scene(
        &mut self,
        screen: ScreenId,
        scene: SceneId,
        order: &[SceneId],
        modifiers: Modifiers,
    ) -> bool {
        self.only(List::Scenes);
        if self.scenes_on != Some(screen) {
            self.scenes.clear();
            self.scenes_on = Some(screen);
        }
        self.scenes.click(scene, order, modifiers)
    }

    /// Several scenes are picked in `screen`'s column, `scene` among them.
    pub(crate) fn scene_picked(&self, screen: ScreenId, scene: SceneId) -> bool {
        self.scenes_on == Some(screen) && self.scenes.many() && self.scenes.contains(scene)
    }

    /// A click on a layer of `of`; true for a plain click.
    pub(crate) fn click_layer(
        &mut self,
        of: EditTarget,
        item: ItemId,
        order: &[ItemId],
        modifiers: Modifiers,
    ) -> bool {
        self.only(List::Layers);
        if self.layers_of != Some(of) {
            self.layers.clear();
            self.layers_of = Some(of);
        }
        self.layers.click(item, order, modifiers)
    }

    /// Picks these layers of `of` (the pasted ones).
    pub(crate) fn pick_layers(&mut self, of: EditTarget, items: Vec<ItemId>) {
        self.only(List::Layers);
        self.layers_of = Some(of);
        self.layers.set(items);
    }

    /// The picked layers of `of`, when there are several.
    pub(crate) fn layers_in(&self, of: EditTarget) -> &[ItemId] {
        if self.layers_of == Some(of) && self.layers.many() {
            &self.layers.ids
        } else {
            &[]
        }
    }
}

/// The `(entry, index)` moves that put `group` (in this order) before or
/// after `target` in a list where a move takes an entry out and puts it
/// back at `index` (the playlists). Nothing when `target` is in the group.
pub(crate) fn flat_group_moves<T: Copy + PartialEq>(
    order: &[T],
    group: &[T],
    target: T,
    after: bool,
) -> Vec<(T, usize)> {
    if group.contains(&target) {
        return Vec::new();
    }
    let mut list = order.to_vec();
    let mut anchor = target;
    let mut moves = Vec::new();
    for &g in group {
        let Some(from) = list.iter().position(|i| *i == g) else {
            continue;
        };
        list.remove(from);
        let Some(at) = list.iter().position(|i| *i == anchor) else {
            continue;
        };
        let index = if after { at + 1 } else { at };
        list.insert(index, g);
        moves.push((g, index));
        if after {
            anchor = g;
        }
    }
    moves
}

/// Where a group of scenes goes in `section`: before or after a scene of
/// it, or at its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SceneSpot {
    Before(SceneId),
    After(SceneId),
    End,
}

/// The `scene.move` commands that put `group` (in this order) into
/// `section` at `spot`, worked out the way the engine applies them.
/// Nothing when the spot is next to a scene of the group itself.
pub(crate) fn scene_group_moves(
    project: &Project,
    group: &[SceneId],
    section: Option<SectionId>,
    spot: SceneSpot,
) -> Vec<Command> {
    if let SceneSpot::Before(s) | SceneSpot::After(s) = spot
        && group.contains(&s)
    {
        return Vec::new();
    }
    let mut rows: Vec<(SceneId, Option<SectionId>)> =
        project.scenes.iter().map(|s| (s.id, s.section)).collect();
    let mut spot = spot;
    let mut moves = Vec::new();
    for &g in group {
        let Some(from) = rows.iter().position(|(id, _)| *id == g) else {
            continue;
        };
        rows.remove(from);
        let in_section: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].1 == section).collect();
        let place = |id: SceneId| in_section.iter().position(|&i| rows[i].0 == id);
        let index = match spot {
            SceneSpot::Before(s) => place(s),
            SceneSpot::After(s) => place(s).map(|k| k + 1),
            SceneSpot::End => Some(in_section.len()),
        };
        let Some(index) = index else {
            continue;
        };
        let at = match (in_section.get(index), in_section.last()) {
            (Some(&i), _) => i,
            (None, Some(&last)) => last + 1,
            (None, None) => rows.len(),
        };
        rows.insert(at, (g, section));
        moves.push(Command::SceneMove {
            scene: Ref::from(g),
            index,
            section: section.map(Ref::from),
            no_section: section.is_none(),
        });
        if let SceneSpot::After(_) = spot {
            spot = SceneSpot::After(g);
        }
    }
    moves
}

impl Workspace {
    /// Runs `commands` as one undo step (one command runs as itself).
    pub(super) fn run_batch(&mut self, mut commands: Vec<Command>) -> Option<phos_core::Reply> {
        match commands.len() {
            0 => None,
            1 => commands.pop().and_then(|c| self.run(c)),
            _ => self.run(Command::Batch { commands }),
        }
    }

    /// Right-click on picked scenes: what to do with all of them.
    pub(super) fn scenes_menu(&mut self, ui: &mut egui::Ui, snap: &Snapshot, screen: ScreenId) {
        let project = &snap.project;
        let order: Vec<SceneId> = project.scenes.iter().map(|s| s.id).collect();
        let picked = self.picks.scenes.in_order(&order);
        let Some(on) = project.screen(screen) else {
            return;
        };
        heading(ui, &tf("picked-scenes", &[("count", &picked.len())]));
        if ui.button(t("duplicate-scenes")).clicked() {
            ui.close();
            let commands = picked
                .iter()
                .map(|s| Command::SceneDuplicate {
                    scene: Ref::from(*s),
                    name: None,
                    copies: Vec::new(),
                })
                .collect();
            self.run_batch(commands);
        }
        ui.menu_button(t("move-to-section"), |ui| {
            let targets = std::iter::once((None, t("no-section").to_owned())).chain(
                project
                    .sections
                    .iter()
                    .map(|s| (Some(s.id), s.name.clone())),
            );
            for (section, name) in targets {
                if ui.button(name).clicked() {
                    ui.close();
                    let moves = scene_group_moves(project, &picked, section, SceneSpot::End);
                    self.run_batch(moves);
                }
            }
        });
        let skipped = |s: &SceneId| on.excludes(*s);
        let any_shown = picked.iter().any(|s| !skipped(s));
        let any_skipped = picked.iter().any(skipped);
        for (label, excluded, enabled) in [
            (t("exclude-here"), true, any_shown),
            (t("include-here"), false, any_skipped),
        ] {
            if ui.add_enabled(enabled, egui::Button::new(label)).clicked() {
                ui.close();
                let commands = picked
                    .iter()
                    .filter(|s| skipped(s) != excluded)
                    .map(|s| Command::SceneSetExcluded {
                        screen: Ref::from(screen),
                        scene: Ref::from(*s),
                        excluded,
                    })
                    .collect();
                self.run_batch(commands);
            }
        }
        ui.separator();
        let delete = tf("delete-scenes", &[("count", &picked.len())]);
        if ui
            .button(RichText::new(delete).color(palette::LIVE_TEXT))
            .clicked()
        {
            ui.close();
            let commands = picked
                .iter()
                .map(|s| Command::SceneDelete {
                    scene: Ref::from(*s),
                })
                .collect();
            self.run_batch(commands);
            self.picks.scenes.clear();
        }
    }

    /// Right-click on picked layers: show or hide, lock or unlock, remove.
    pub(super) fn layers_menu(&mut self, ui: &mut egui::Ui, items: &[SceneItem]) {
        let picked: Vec<&SceneItem> = items
            .iter()
            .filter(|i| self.picks.layers.contains(i.id))
            .collect();
        heading(ui, &tf("picked-layers", &[("count", &picked.len())]));
        // FB-18 follow-up: copy them all; ⌘V pastes them in this order.
        let copy =
            egui::Button::new(tf("copy-layers", &[("count", &picked.len())])).shortcut_text("⌘C");
        if ui.add(copy).clicked() {
            ui.close();
            let snap = self.engine().snapshot();
            let ids = picked.iter().map(|i| i.id).collect();
            self.copy_layers(ui.ctx(), &snap.project, ids);
        }
        let ids: Vec<ItemId> = picked.iter().map(|i| i.id).collect();
        self.picked_format_menu(ui, &ids);
        let snap = self.engine().snapshot();
        self.arrange_menu(ui, &snap.project, &ids);
        ui.separator();
        type Set = fn(&mut Command, bool);
        type Applies = fn(&SceneItem) -> bool;
        let show: Set = |c, v| {
            if let Command::ItemUpdate { visible, .. } = c {
                *visible = Some(v);
            }
        };
        let lock: Set = |c, v| {
            if let Command::ItemUpdate { locked, .. } = c {
                *locked = Some(v);
            }
        };
        let rows: [(&str, Set, bool, Applies); 4] = [
            (t("show-layers"), show, true, |i| !i.visible),
            (t("hide-layers"), show, false, |i| i.visible),
            (t("lock"), lock, true, |i| !i.locked),
            (t("unlock"), lock, false, |i| i.locked),
        ];
        for (label, set, value, applies) in rows {
            let targets: Vec<ItemId> = picked.iter().filter(|i| applies(i)).map(|i| i.id).collect();
            if ui
                .add_enabled(!targets.is_empty(), egui::Button::new(label))
                .clicked()
            {
                ui.close();
                let commands = targets
                    .into_iter()
                    .map(|id| item_update(id, |c| set(c, value)))
                    .collect();
                self.run_batch(commands);
            }
        }
        ui.separator();
        let remove = tf("remove-layers", &[("count", &picked.len())]);
        if ui
            .button(RichText::new(remove).color(palette::LIVE_TEXT))
            .clicked()
        {
            ui.close();
            let commands = picked
                .iter()
                .map(|i| Command::ItemRemove { item: i.id })
                .collect();
            self.run_batch(commands);
            self.picks.layers.clear();
            self.selected_item = None;
        }
    }

    /// Right-click on picked playlist entries: remove them.
    pub(super) fn playlist_menu(&mut self, ui: &mut egui::Ui, list: List, order: &[EntryId]) {
        let picked = match list {
            List::Passages => self.picks.passages.in_order(order),
            _ => self.picks.songs.in_order(order),
        };
        heading(ui, &tf("picked-entries", &[("count", &picked.len())]));
        let remove = tf("playlist-remove-many", &[("count", &picked.len())]);
        if ui
            .button(RichText::new(remove).color(palette::LIVE_TEXT))
            .clicked()
        {
            ui.close();
            let commands = picked
                .iter()
                .map(|e| Command::PlaylistRemove { entry: *e })
                .collect();
            self.run_batch(commands);
            self.picks.songs.clear();
            self.picks.passages.clear();
        }
    }

    /// Picked playlist entries dragged onto `target`: they move together.
    pub(super) fn drop_entries(
        &mut self,
        list: List,
        order: &[EntryId],
        target: EntryId,
        after: bool,
    ) {
        let picks = match list {
            List::Passages => &self.picks.passages,
            _ => &self.picks.songs,
        };
        let group = picks.in_order(order);
        let commands = flat_group_moves(order, &group, target, after)
            .into_iter()
            .map(|(entry, index)| Command::PlaylistMove { entry, index })
            .collect();
        self.run_batch(commands);
    }

    /// Right-click on picked elements: add them to the scene being edited,
    /// or delete them.
    pub(super) fn elements_menu(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let order: Vec<SourceId> = snap.project.sources.keys().copied().collect();
        let picked = self.picks.elements.in_order(&order);
        heading(ui, &tf("picked-elements", &[("count", &picked.len())]));
        let target = self
            .active_screen
            .or_else(|| snap.project.screens.first().map(|s| s.id))
            .and_then(|screen| self.shown_scene(snap, screen).map(|scene| (screen, scene)));
        let label = match target.and_then(|(_, scene)| snap.project.scene(scene)) {
            Some(scene) => tf("add-to-scene", &[("scene", &scene.name)]),
            None => t("add-to-scene-none").to_owned(),
        };
        if ui
            .add_enabled(target.is_some(), egui::Button::new(label))
            .clicked()
            && let Some((screen, scene)) = target
        {
            ui.close();
            let commands = picked
                .iter()
                .map(|s| Command::ItemAdd {
                    screen: Ref::from(screen),
                    scene: Ref::from(scene),
                    source: Ref::from(*s),
                    transform: None,
                })
                .collect();
            self.run_batch(commands);
        }
        self.picked_elements_format_menu(ui, &picked);
        ui.separator();
        let delete = tf("delete-elements", &[("count", &picked.len())]);
        if ui
            .button(RichText::new(delete).color(palette::LIVE_TEXT))
            .on_hover_text(t("delete-element-hint"))
            .clicked()
        {
            ui.close();
            let commands = picked
                .iter()
                .filter(|s| {
                    snap.project
                        .sources
                        .get(*s)
                        .is_some_and(|s| !s.kind.is_builtin())
                })
                .map(|s| Command::SourceDelete {
                    source: Ref::from(*s),
                })
                .collect();
            self.run_batch(commands);
            self.picks.elements.clear();
            self.selected_source = None;
        }
    }

    /// The Inspector with several elements picked: their names, and for
    /// text elements one style editor that changes all of them.
    pub(super) fn elements_inspector(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let order: Vec<SourceId> = snap.project.sources.keys().copied().collect();
        let picked: Vec<&phos_core::model::Source> = self
            .picks
            .elements
            .in_order(&order)
            .iter()
            .filter_map(|id| snap.project.sources.get(id))
            .collect();
        ui.label(
            RichText::new(tf("picked-elements", &[("count", &picked.len())]))
                .font(crate::fonts::semibold(15.0)),
        );
        let names: Vec<&str> = picked.iter().map(|s| s.name.as_str()).collect();
        ui.add(
            egui::Label::new(
                RichText::new(names.join(", "))
                    .small()
                    .color(palette::TEXT_DIM),
            )
            .wrap(),
        );
        ui.add_space(8.0);
        let styled: Vec<&&phos_core::model::Source> = picked
            .iter()
            .filter(|s| text_style::is_text(&s.kind))
            .collect();
        let Some(first) = styled.first() else {
            ui.label(
                RichText::new(t("picked-no-shared"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
            return;
        };
        if styled.len() < picked.len() {
            ui.label(
                RichText::new(tf("picked-text-only", &[("count", &styled.len())]))
                    .small()
                    .color(palette::TEXT_DIM),
            );
        }
        let commands = text_style::editor(
            ui,
            &first.kind,
            &first.props,
            None,
            text_style::Target::Source(first.id),
            None,
        );
        // The same change for every picked text element, as one batch: an
        // edit of several values (FB-52: a typeface) comes as a batch of
        // its own, which is opened up (no batch inside a batch).
        let mut all = Vec::new();
        for command in commands {
            let parts = match command {
                Command::Batch { commands } => commands,
                command => vec![command],
            };
            for part in &parts {
                for source in &styled {
                    all.push(retarget(part, source.id));
                }
            }
        }
        self.run_batch(all);
    }
}

/// `command` (a change to one element's property) for another element.
fn retarget(command: &Command, source: SourceId) -> Command {
    let mut command = command.clone();
    match &mut command {
        Command::SourceSetProp { source: s, .. } | Command::SourceRemoveProp { source: s, .. } => {
            *s = Ref::from(source);
        }
        _ => {}
    }
    command
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).small().color(palette::TEXT_DIM));
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos_core::Origin;
    use phos_core::engine::{Engine, EngineConfig};

    #[test]
    fn clicks_pick_one_toggle_or_a_range() {
        let order = [1, 2, 3, 4, 5];
        let mut p = Picked::default();
        assert!(p.click(2, &order, Modifiers::NONE));
        assert!(!p.click(4, &order, Modifiers::SHIFT));
        assert_eq!(p.ids, [2, 3, 4]);
        assert!(!p.click(3, &order, Modifiers::COMMAND));
        assert_eq!(p.ids, [2, 4]);
        assert!(!p.click(5, &order, Modifiers::COMMAND));
        assert_eq!(p.in_order(&order), [2, 4, 5]);
        // A range starts from the last row clicked.
        assert!(!p.click(1, &order, Modifiers::SHIFT));
        assert_eq!(p.ids, [1, 2, 3, 4, 5]);
        assert!(p.click(3, &order, Modifiers::NONE));
        assert_eq!(p.ids, [3]);
        assert!(!p.many());
    }

    #[test]
    fn a_group_moves_before_or_after_a_row() {
        let order = ['a', 'b', 'c', 'd', 'e'];
        let apply = |moves: Vec<(char, usize)>| {
            let mut list = order.to_vec();
            for (g, index) in moves {
                let from = list.iter().position(|i| *i == g).unwrap();
                list.remove(from);
                list.insert(index.min(list.len()), g);
            }
            list.into_iter().collect::<String>()
        };
        assert_eq!(
            apply(flat_group_moves(&order, &['a', 'c'], 'e', false)),
            "bdace"
        );
        assert_eq!(
            apply(flat_group_moves(&order, &['a', 'c'], 'e', true)),
            "bdeac"
        );
        assert_eq!(
            apply(flat_group_moves(&order, &['d', 'e'], 'a', false)),
            "deabc"
        );
        assert!(flat_group_moves(&order, &['a', 'c'], 'c', false).is_empty());
    }

    #[test]
    fn scenes_move_together_into_a_section() {
        let engine = Engine::start(Project::default(), None, EngineConfig::default());
        let h = engine.handle();
        let run = |json: &str| h.execute(serde_json::from_str(json).unwrap(), Origin::Ui);
        for name in ["A", "B", "C", "D"] {
            run(&format!(r#"{{"type":"scene.create","name":"{name}"}}"#)).unwrap();
        }
        run(r#"{"type":"section.create","name":"Songs"}"#).unwrap();
        run(r#"{"type":"scene.create","name":"E"}"#).unwrap();
        run(r#"{"type":"scene.move","scene":"E","index":0,"section":"Songs"}"#).unwrap();
        let names = |section: Option<SectionId>| -> String {
            let snap = h.snapshot();
            snap.project
                .scenes_in(section)
                .map(|s| s.name.clone())
                .collect::<Vec<_>>()
                .join("")
        };
        let snap = h.snapshot();
        let id = |name: &str| {
            snap.project
                .scenes
                .iter()
                .find(|s| s.name == name)
                .unwrap()
                .id
        };
        let songs = snap.project.sections[0].id;

        // A and C after E, in the Songs section, in their order.
        let moves = scene_group_moves(
            &snap.project,
            &[id("A"), id("C")],
            Some(songs),
            SceneSpot::After(id("E")),
        );
        h.execute(Command::Batch { commands: moves }, Origin::Ui)
            .unwrap();
        assert_eq!(names(Some(songs)), "EAC");
        assert_eq!(names(None), "BD");

        // Back out of the section, before D.
        let snap = h.snapshot();
        let moves = scene_group_moves(
            &snap.project,
            &[id("A"), id("C")],
            None,
            SceneSpot::Before(id("D")),
        );
        h.execute(Command::Batch { commands: moves }, Origin::Ui)
            .unwrap();
        assert_eq!(names(None), "BACD");
        assert_eq!(names(Some(songs)), "E");

        // To the end of a section.
        let snap = h.snapshot();
        let moves = scene_group_moves(
            &snap.project,
            &[id("B"), id("D")],
            Some(songs),
            SceneSpot::End,
        );
        h.execute(Command::Batch { commands: moves }, Origin::Ui)
            .unwrap();
        assert_eq!(names(Some(songs)), "EBD");
    }
}
