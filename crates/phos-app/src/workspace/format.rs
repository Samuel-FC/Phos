//! Copy Format (FB-32): copy the look of a layer or an element and paste it
//! onto others of the same type. The text kinds (text, lyrics, Bible,
//! timers, clocks, the stage message, the video countdown) share one style.
//! From a layer it also copies its place: X, Y, size, rotation, crop,
//! opacity and blend. The text and the file stay.

use phos_core::Snapshot;
use phos_core::command::{Command, Ref};
use phos_core::ids::{ItemId, SourceId};
use phos_core::model::{BlendMode, Project, SceneItem, Source, SourceKind, Transform};
use phos_core::props::{PropValue, PropertyBag, keys};

use super::arrange::{Placed, placed};
use super::{Workspace, text_style};
use crate::i18n::{t, tf};

/// A copied format.
#[derive(Clone, Debug)]
pub(crate) struct CopiedFormat {
    /// The kind it came from.
    kind: SourceKind,
    /// Its style: for a text kind every style key, with the built-in value
    /// where none is set.
    style: PropertyBag,
    /// A layer's place, opacity and blend (not when copied from an element).
    look: Option<Look>,
}

#[derive(Clone, Copy, Debug)]
struct Look {
    transform: Transform,
    opacity: f32,
    blend: BlendMode,
}

impl CopiedFormat {
    /// The format of a layer: its element's style with the layer's
    /// overrides, and its place.
    pub(crate) fn of_layer(source: &Source, item: &SceneItem) -> Self {
        Self {
            kind: source.kind.clone(),
            style: style_of(&source.kind, &source.props.merged(&item.overrides)),
            look: Some(Look {
                transform: item.transform,
                opacity: item.opacity,
                blend: item.blend,
            }),
        }
    }

    /// The format of an element: its style (global defaults).
    pub(crate) fn of_element(source: &Source) -> Self {
        Self {
            kind: source.kind.clone(),
            style: style_of(&source.kind, &source.props),
            look: None,
        }
    }

    /// Whether an element of `kind` can take this format.
    pub(crate) fn fits(&self, kind: &SourceKind) -> bool {
        (text_style::is_text(&self.kind) && text_style::is_text(kind))
            || std::mem::discriminant(&self.kind) == std::mem::discriminant(kind)
    }

    /// The style values that apply to an element of `kind`: the keys it
    /// has. A clock's format and a timer's are not the same thing.
    fn style_for<'a>(&'a self, kind: &SourceKind) -> Vec<(&'a str, &'a PropValue)> {
        let clock = |k: &SourceKind| matches!(k, SourceKind::Clock);
        let text = text_style::is_text(kind);
        let own = text.then(|| text_style::style_keys(kind));
        self.style
            .0
            .iter()
            .filter(|(key, _)| match &own {
                Some(own) => own.contains(&key.as_str()),
                None => true,
            })
            .filter(|(key, _)| key.as_str() != keys::FORMAT || clock(&self.kind) == clock(kind))
            .map(|(key, value)| (key.as_str(), value))
            .collect()
    }

    /// The commands that give a layer this format: overrides where its
    /// element differs, and the copied place.
    pub(crate) fn onto_layer(&self, source: &Source, item: &SceneItem) -> Vec<Command> {
        let mut commands = Vec::new();
        let style = self.style_for(&source.kind);
        for (key, value) in &style {
            let base = text_style::style_value(&source.kind, &source.props, key);
            let overridden = item.overrides.get(key);
            if base.as_ref() == Some(*value) {
                if overridden.is_some() {
                    commands.push(Command::ItemResetOverride {
                        item: item.id,
                        key: (*key).to_owned(),
                    });
                }
            } else if overridden != Some(*value) {
                commands.push(Command::ItemSetOverride {
                    item: item.id,
                    key: (*key).to_owned(),
                    value: (*value).clone(),
                });
            }
        }
        // Same kind, not text: what the copy doesn't have, the layer drops.
        if !text_style::is_text(&source.kind) {
            for key in item.overrides.0.keys() {
                if key != keys::TEXT && !style.iter().any(|(k, _)| k == key) {
                    commands.push(Command::ItemResetOverride {
                        item: item.id,
                        key: key.clone(),
                    });
                }
            }
        }
        if let Some(look) = self.look
            && (item.transform != look.transform
                || item.opacity != look.opacity
                || item.blend != look.blend)
        {
            commands.push(Command::ItemUpdate {
                item: item.id,
                name: None,
                transform: Some(look.transform),
                opacity: Some(look.opacity),
                visible: None,
                locked: None,
                blend: Some(look.blend),
            });
        }
        commands
    }

    /// The commands that give an element this style (its global defaults).
    pub(crate) fn onto_element(&self, source: &Source) -> Vec<Command> {
        self.style_for(&source.kind)
            .into_iter()
            .filter(|(key, value)| source.props.get(key) != Some(*value))
            .map(|(key, value)| Command::SourceSetProp {
                source: Ref::from(source.id),
                key: key.to_owned(),
                value: value.clone(),
            })
            .collect()
    }
}

/// The style of an element of `kind` with these effective properties: for
/// a text kind every style key it has, else every property but the text.
fn style_of(kind: &SourceKind, props: &PropertyBag) -> PropertyBag {
    if text_style::is_text(kind) {
        let mut style = PropertyBag::new();
        for key in text_style::style_keys(kind) {
            if let Some(value) = text_style::style_value(kind, props, key) {
                style.set(key, value);
            }
        }
        style
    } else {
        let mut style = props.clone();
        style.remove(keys::TEXT);
        style
    }
}

impl Workspace {
    /// Copy Format and Paste Format in a layer's menu.
    pub(super) fn layer_format_menu(&mut self, ui: &mut egui::Ui, project: &Project, item: ItemId) {
        let Some(Placed { item: layer, .. }) = placed(project, item) else {
            return;
        };
        let Some(source) = project.sources.get(&layer.source) else {
            return;
        };
        if ui
            .add(egui::Button::new(t("copy-format")).shortcut_text("⌥⌘C"))
            .clicked()
        {
            self.format = Some(CopiedFormat::of_layer(source, layer));
            ui.close();
        }
        if let Some(format) = &self.format {
            let fits = format.fits(&source.kind);
            let button = ui
                .add_enabled(
                    fits,
                    egui::Button::new(t("paste-format")).shortcut_text("⌥⌘V"),
                )
                .on_disabled_hover_text(tf(
                    "paste-format-other",
                    &[("kind", &format.kind.label())],
                ));
            if button.clicked() {
                self.paste_format_layers(project, &[item]);
                ui.close();
            }
        }
    }

    /// Copy Format and Paste Format in an element's menu.
    pub(super) fn element_format_menu(&mut self, ui: &mut egui::Ui, source: &Source) {
        if ui
            .add(egui::Button::new(t("copy-format")).shortcut_text("⌥⌘C"))
            .clicked()
        {
            self.format = Some(CopiedFormat::of_element(source));
            ui.close();
        }
        if let Some(format) = &self.format {
            let fits = format.fits(&source.kind);
            let button = ui
                .add_enabled(
                    fits,
                    egui::Button::new(t("paste-format")).shortcut_text("⌥⌘V"),
                )
                .on_disabled_hover_text(tf(
                    "paste-format-other",
                    &[("kind", &format.kind.label())],
                ));
            if button.clicked() {
                let snap = self.engine().snapshot();
                self.paste_format_elements(&snap.project, &[source.id]);
                ui.close();
            }
        }
    }

    /// "Paste Format to n Layers" in the menu of picked layers.
    pub(super) fn picked_format_menu(&mut self, ui: &mut egui::Ui, items: &[ItemId]) {
        if self.format.is_none() {
            return;
        }
        let label = tf("paste-format-layers", &[("count", &items.len())]);
        if ui
            .add(egui::Button::new(label).shortcut_text("⌥⌘V"))
            .clicked()
        {
            let snap = self.engine().snapshot();
            self.paste_format_layers(&snap.project, items);
            ui.close();
        }
    }

    /// "Paste Format to n Elements" in the menu of picked elements.
    pub(super) fn picked_elements_format_menu(&mut self, ui: &mut egui::Ui, sources: &[SourceId]) {
        if self.format.is_none() {
            return;
        }
        let label = tf("paste-format-elements", &[("count", &sources.len())]);
        if ui.button(label).clicked() {
            let snap = self.engine().snapshot();
            self.paste_format_elements(&snap.project, sources);
            ui.close();
        }
    }

    /// Pastes the copied format onto layers, as one undo step; the ones of
    /// another type are skipped (and said so).
    pub(super) fn paste_format_layers(&mut self, project: &Project, items: &[ItemId]) {
        let Some(format) = self.format.clone() else {
            return;
        };
        let mut commands = Vec::new();
        let mut skipped = 0;
        for id in items {
            let Some(Placed { item, .. }) = placed(project, *id) else {
                continue;
            };
            match project.sources.get(&item.source) {
                Some(source) if format.fits(&source.kind) => {
                    commands.extend(format.onto_layer(source, item));
                }
                _ => skipped += 1,
            }
        }
        self.run_batch(commands);
        if skipped > 0 {
            self.notice(tf(
                "paste-format-skipped",
                &[("count", &skipped), ("kind", &format.kind.label())],
            ));
        }
    }

    /// Pastes the copied style onto elements, as one undo step.
    pub(super) fn paste_format_elements(&mut self, project: &Project, sources: &[SourceId]) {
        let Some(format) = self.format.clone() else {
            return;
        };
        let mut commands = Vec::new();
        let mut skipped = 0;
        for id in sources {
            match project.sources.get(id) {
                Some(source) if format.fits(&source.kind) => {
                    commands.extend(format.onto_element(source));
                }
                _ => skipped += 1,
            }
        }
        self.run_batch(commands);
        if skipped > 0 {
            self.notice(tf(
                "paste-format-skipped",
                &[("count", &skipped), ("kind", &format.kind.label())],
            ));
        }
    }

    /// ⌥⌘C copies the format of the selected layer or element; ⌥⌘V pastes
    /// it onto the picked layers, the selected layer, or the picked or
    /// selected elements.
    pub(super) fn format_keys(&mut self, ctx: &egui::Context, snap: &Snapshot) {
        use egui::{Key, KeyboardShortcut, Modifiers};
        let both = Modifiers::COMMAND | Modifiers::ALT;
        let (copy, paste) = ctx.input_mut(|i| {
            (
                i.consume_shortcut(&KeyboardShortcut::new(both, Key::C)),
                i.consume_shortcut(&KeyboardShortcut::new(both, Key::V)),
            )
        });
        let project = &snap.project;
        if copy {
            if let Some(Placed { item, .. }) = self.selected_item.and_then(|id| placed(project, id))
                && let Some(source) = project.sources.get(&item.source)
            {
                self.format = Some(CopiedFormat::of_layer(source, item));
            } else if let Some(source) =
                self.selected_source.and_then(|id| project.sources.get(&id))
            {
                self.format = Some(CopiedFormat::of_element(source));
            }
        }
        if paste && self.format.is_some() {
            if let Some(item) = self.selected_item {
                let items = self.layers_to_copy(project, item);
                self.paste_format_layers(project, &items);
            } else {
                let order: Vec<SourceId> = project.sources.keys().copied().collect();
                let mut sources = self.picks.elements.in_order(&order);
                if sources.is_empty() {
                    sources.extend(self.selected_source);
                }
                self.paste_format_elements(project, &sources);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phos_core::props::Rgba;

    fn text_source(kind: SourceKind, props: PropertyBag) -> Source {
        let mut source = Source::new("Element", kind);
        source.props = source.props.merged(&props);
        source
    }

    fn layer(source: &Source, x: f32) -> SceneItem {
        let mut item = SceneItem::new(
            source.id,
            Transform {
                x,
                y: 10.0,
                width: 300.0,
                height: 100.0,
                ..Transform::default()
            },
        );
        item.opacity = 0.5;
        item
    }

    #[test]
    fn a_layer_format_goes_onto_another_text_kind() {
        let red = PropValue::Color(Rgba::rgb(255, 0, 0));
        let from = text_source(
            SourceKind::Clock,
            PropertyBag::new()
                .with(keys::COLOR, red.clone())
                .with(keys::BOLD, PropValue::Bool(true)),
        );
        let mut from_layer = layer(&from, 400.0);
        from_layer
            .overrides
            .set(keys::FONT_SIZE, PropValue::Number(120.0));
        let format = CopiedFormat::of_layer(&from, &from_layer);
        assert_eq!(
            format.style.get(keys::FORMAT),
            Some(&PropValue::Text("HH:mm".into()))
        );

        let to = text_source(
            SourceKind::Timer {
                timer: phos_core::ids::TimerId::new(),
            },
            PropertyBag::new(),
        );
        assert!(format.fits(&to.kind));
        let mut to_layer = layer(&to, 0.0);
        to_layer
            .overrides
            .set(keys::COLOR, PropValue::Color(Rgba::WHITE));
        let commands = format.onto_layer(&to, &to_layer);
        let set = |key: &str| {
            commands.iter().find_map(|c| match c {
                Command::ItemSetOverride { key: k, value, .. } if k == key => Some(value.clone()),
                _ => None,
            })
        };
        assert_eq!(set(keys::COLOR), Some(red));
        assert_eq!(set(keys::BOLD), Some(PropValue::Bool(true)));
        assert_eq!(set(keys::FONT_SIZE), Some(PropValue::Number(120.0)));
        assert_eq!(set(keys::FORMAT), None, "a clock's format is not a timer's");
        assert_eq!(set(keys::TEXT), None);
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::ItemUpdate { transform: Some(t), opacity: Some(o), .. }
                if t.x == 400.0 && t.width == 300.0 && (*o - 0.5).abs() < 1e-6
        )));
        // Pasted again: nothing left to change.
        let mut done = to_layer.clone();
        for c in &commands {
            match c {
                Command::ItemSetOverride { key, value, .. } => {
                    done.overrides.set(key, value.clone())
                }
                Command::ItemResetOverride { key, .. } => {
                    done.overrides.remove(key);
                }
                Command::ItemUpdate {
                    transform: Some(t),
                    opacity: Some(o),
                    ..
                } => {
                    done.transform = *t;
                    done.opacity = *o;
                }
                _ => {}
            }
        }
        assert_eq!(format.onto_layer(&to, &done), Vec::new());
    }

    #[test]
    fn only_the_same_type_takes_it_and_elements_get_the_style() {
        let image = Source::new(
            "Logo",
            SourceKind::Image {
                path: "/logo.png".into(),
            },
        );
        let text = text_source(SourceKind::Text, PropertyBag::new());
        let format = CopiedFormat::of_layer(&image, &layer(&image, 5.0));
        assert!(!format.fits(&text.kind));
        assert!(format.fits(&image.kind));

        let styled = text_source(
            SourceKind::Text,
            PropertyBag::new()
                .with(keys::TEXT, PropValue::Text("Welcome".into()))
                .with(keys::FONT_SIZE, PropValue::Number(90.0)),
        );
        let format = CopiedFormat::of_element(&styled);
        assert!(format.look.is_none());
        let lyrics = text_source(SourceKind::LyricsCurrent, PropertyBag::new());
        let commands = format.onto_element(&lyrics);
        assert!(commands.iter().any(|c| matches!(
            c,
            Command::SourceSetProp { key, value: PropValue::Number(n), .. }
                if key == keys::FONT_SIZE && *n == 90.0
        )));
        assert!(
            !commands
                .iter()
                .any(|c| matches!(c, Command::SourceSetProp { key, .. } if key == keys::TEXT)),
            "the text stays"
        );
    }
}
