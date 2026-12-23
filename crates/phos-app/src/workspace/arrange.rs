//! Where a layer is, in a scene or on a slide (FB-62), and putting layers
//! on the whole screen: Full Screen (⌘F) and Center on Screen (⌘D), FB-63.

use phos_core::Snapshot;
use phos_core::command::Command;
use phos_core::ids::ItemId;
use phos_core::model::{Project, SceneItem, Size, SourceKind, Transform};
use phos_render::thread::EditTarget;

use super::{Workspace, item_update};
use crate::canvas_editor::bounds;
use crate::i18n::t;

/// A layer with where it is: a scene on a screen, or a designed slide.
#[derive(Clone, Copy)]
pub(super) struct Placed<'a> {
    pub(super) of: EditTarget,
    pub(super) item: &'a SceneItem,
}

/// Finds a layer, in a scene or on a slide.
pub(super) fn placed(project: &Project, id: ItemId) -> Option<Placed<'_>> {
    if let Some((screen, scene, item)) = project.item(id) {
        let of = EditTarget::Scene(screen, scene);
        return Some(Placed { of, item });
    }
    let (source, slide, item) = project.slide_item(id)?;
    let of = EditTarget::Slide(source, slide);
    Some(Placed { of, item })
}

/// The layers of a scene on a screen or of a slide, bottom first, and the
/// size of their canvas.
pub(super) fn layers_of(project: &Project, of: EditTarget) -> Option<(Size, &[SceneItem])> {
    match of {
        EditTarget::Scene(screen, scene) => {
            let screen = project.screen(screen)?;
            let items = screen.instances.get(&scene).map_or(&[][..], |i| &i.items);
            Some((screen.canvas, items))
        }
        EditTarget::Slide(source, slide) => match &project.sources.get(&source)?.kind {
            SourceKind::Slideshow(show) => Some((show.size, show.slide(slide)?.items())),
            _ => None,
        },
    }
}

/// What ⌘F and ⌘D do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Arrange {
    /// The layer's box is the screen, upright and not cropped. Its Scale
    /// still says how a picture sits in it.
    FullScreen,
    /// In the middle of the screen; several layers move as one group.
    Center,
}

/// The new places of `boxes` on a canvas of `size`; those that stay where
/// they are are left out.
pub(super) fn arranged(
    boxes: &[(ItemId, Transform)],
    size: Size,
    how: Arrange,
) -> Vec<(ItemId, Transform)> {
    let group = boxes
        .iter()
        .map(|(_, t)| bounds(t))
        .reduce(|all, b| all.union(b));
    let Some(group) = group else {
        return Vec::new();
    };
    // Whole pixels, so text stays sharp.
    let dx = ((size.width as f32 - group.width()) / 2.0).round() - group.min.x;
    let dy = ((size.height as f32 - group.height()) / 2.0).round() - group.min.y;
    boxes
        .iter()
        .filter_map(|(id, old)| {
            let new = match how {
                Arrange::FullScreen => Transform::fill(size),
                Arrange::Center => Transform {
                    x: old.x + dx,
                    y: old.y + dy,
                    ..*old
                },
            };
            (new != *old).then_some((*id, new))
        })
        .collect()
}

impl Workspace {
    /// Full Screen and Center on Screen for these layers of one canvas, as
    /// one undo step. Locked layers stay where they are.
    pub(super) fn arrange(&mut self, project: &Project, items: &[ItemId], how: Arrange) {
        let Some((size, layers)) = items
            .first()
            .and_then(|id| placed(project, *id))
            .and_then(|p| layers_of(project, p.of))
        else {
            return;
        };
        let boxes: Vec<(ItemId, Transform)> = layers
            .iter()
            .filter(|i| items.contains(&i.id) && !i.locked)
            .map(|i| (i.id, i.transform))
            .collect();
        let commands = arranged(&boxes, size, how)
            .into_iter()
            .map(|(id, new)| {
                item_update(id, |u| {
                    if let Command::ItemUpdate { transform, .. } = u {
                        *transform = Some(new);
                    }
                })
            })
            .collect();
        self.run_batch(commands);
    }

    /// Full Screen and Center on Screen in the menu of one or more layers.
    pub(super) fn arrange_menu(&mut self, ui: &mut egui::Ui, project: &Project, items: &[ItemId]) {
        let movable = items
            .iter()
            .any(|id| placed(project, *id).is_some_and(|p| !p.item.locked));
        for (label, shortcut, how) in [
            (t("full-screen-layer"), "⌘F", Arrange::FullScreen),
            (t("center-layer"), "⌘D", Arrange::Center),
        ] {
            let button = egui::Button::new(label).shortcut_text(shortcut);
            if ui.add_enabled(movable, button).clicked() {
                self.arrange(project, items, how);
                ui.close();
            }
        }
    }

    /// ⌘F and ⌘D on the selected layer, or on all picked ones.
    pub(super) fn arrange_keys(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let Some(item) = self.selected_item else {
            return;
        };
        for (key, how) in [(Key::F, Arrange::FullScreen), (Key::D, Arrange::Center)] {
            let shortcut = KeyboardShortcut::new(Modifiers::COMMAND, key);
            if ctx.input_mut(|i| i.consume_shortcut(&shortcut)) {
                let items = self.layers_to_copy(&snap.project, item);
                self.arrange(&snap.project, &items, how);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: f32, y: f32, width: f32, height: f32) -> Transform {
        Transform {
            x,
            y,
            width,
            height,
            ..Transform::fill(Size {
                width: 1,
                height: 1,
            })
        }
    }

    const HD: Size = Size {
        width: 1920,
        height: 1080,
    };

    #[test]
    fn full_screen_is_the_whole_canvas_upright() {
        let id = ItemId::new();
        let turned = Transform {
            rotation: 30.0,
            ..at(10.0, 20.0, 300.0, 400.0)
        };
        let full = Transform::fill(HD);
        assert_eq!(
            arranged(&[(id, turned)], HD, Arrange::FullScreen),
            [(id, full)]
        );
        assert!(
            arranged(&[(id, full)], HD, Arrange::FullScreen).is_empty(),
            "nothing to undo when it already fills the screen"
        );
    }

    #[test]
    fn center_keeps_a_group_together() {
        let (title, line) = (ItemId::new(), ItemId::new());
        let boxes = [
            (title, at(0.0, 0.0, 400.0, 100.0)),
            (line, at(100.0, 110.0, 200.0, 10.0)),
        ];
        assert_eq!(
            arranged(&boxes, HD, Arrange::Center),
            [
                (title, at(760.0, 480.0, 400.0, 100.0)),
                (line, at(860.0, 590.0, 200.0, 10.0)),
            ]
        );
        assert_eq!(
            arranged(&boxes[1..], HD, Arrange::Center),
            [(line, at(860.0, 535.0, 200.0, 10.0))]
        );
    }
}
