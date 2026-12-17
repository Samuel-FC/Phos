//! The Inspector (FB-53): "Inspector · <name>" on top (click the name to
//! rename the element, FB-15), then foldable sections under thin lines,
//! each remembered open or closed: Transform (position, size with a
//! proportion lock, rotation, the six align buttons, scale, opacity, hide
//! after), the text style groups, Properties (named rows, no raw keys) and
//! the element's own settings, folded on a layer.

use std::collections::BTreeSet;

use egui::{Align, Layout, RichText, Sense, vec2};
use probs_core::Snapshot;
use probs_core::command::{Command, Ref};
use probs_core::ids::ItemId;
use probs_core::live::LiveState;
use probs_core::model::{Project, SceneItem, Source, SourceKind, Transform};
use probs_core::props::{Origin, PropValue, effective, keys};

use super::{
    FEED_KEYS, FileKind, MediaStatus, Workspace, item_name, item_update, pick_media,
    prop_editor_wide, shows_picture, status_warning, text_style,
};
use crate::fonts;
use crate::i18n::{t, tf};
use crate::kit::{self, DotAction, IconLook, Num, Seg};
use crate::symbols::Sym;
use crate::theme::{CONTROL_HEIGHT, palette};

/// Where the six align buttons move layers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AlignTo {
    Left,
    Centre,
    Right,
    Top,
    Middle,
    Bottom,
}

impl Workspace {
    pub(super) fn inspector(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let project = &snap.project;
        // A scene's layer, or a designed slide's (FB-10).
        let item = self.selected_item.and_then(|id| {
            project
                .item(id)
                .map(|(_, _, item)| item)
                .or_else(|| project.slide_item(id).map(|(_, _, item)| item))
        });
        let many = item.is_none() && self.picks.elements.many();
        let source = match item {
            Some(item) => project.sources.get(&item.source),
            None if many => None,
            None => self.selected_source.and_then(|id| project.sources.get(&id)),
        };
        // A timer from the Timers tab (FB-55), when nothing else is picked.
        let timer = if item.is_some() || many || source.is_some() {
            self.selected_timer = None;
            None
        } else {
            self.selected_timer.and_then(|id| project.timers.get(&id))
        };
        self.inspector_header(ui, project, item, source, timer.map(|t| t.name.as_str()));
        ui.add_space(4.0);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(item) = item {
                    self.item_inspector(ui, project, &snap.live, item);
                } else if many {
                    self.elements_inspector(ui, snap);
                } else if let Some(source) = source {
                    self.source_inspector(ui, project, &snap.live, source);
                } else if let Some(timer) = timer {
                    self.timer_inspector(ui, timer);
                } else {
                    ui.add_space(8.0);
                    ui.label(RichText::new(t("inspector-empty")).color(palette::TEXT_DIM));
                }
            });
    }

    /// "Inspector · <name>" and the close button.
    fn inspector_header(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        item: Option<&SceneItem>,
        source: Option<&Source>,
        timer: Option<&str>,
    ) {
        ui.horizontal(|ui| {
            ui.set_min_height(CONTROL_HEIGHT);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if kit::icon_button(ui, Sym::Close, t("inspector-close")).clicked() {
                    self.close_inspector();
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(
                        RichText::new(t("inspector"))
                            .font(fonts::semibold(13.0))
                            .color(palette::TEXT_DIM),
                    );
                    if let Some(source) = source {
                        ui.label(RichText::new("·").color(palette::TEXT_DIM));
                        let shown =
                            item.map_or_else(|| source.name.clone(), |i| item_name(project, i));
                        self.element_title(ui, source, &shown);
                    } else if let Some(name) = timer {
                        ui.label(RichText::new("·").color(palette::TEXT_DIM));
                        ui.add(
                            egui::Label::new(RichText::new(name).font(fonts::semibold(13.0)))
                                .truncate(),
                        );
                    }
                });
            });
        });
    }

    /// The inspector's title: click it to rename the element (FB-15).
    /// `shown` is the layer's name, which is the element's unless the
    /// layer has its own. Its tooltip says what kind of element it is.
    fn element_title(&mut self, ui: &mut egui::Ui, source: &Source, shown: &str) {
        // An edit of another element (the selection changed) is kept.
        if self
            .title_edit
            .as_ref()
            .is_some_and(|e| e.source != source.id)
        {
            self.finish_title_edit();
        }
        let Some(edit) = self.title_edit.as_mut() else {
            let hint = match kind_hint(&source.kind) {
                Some(key) => format!("{}: {}\n{}", source.kind.label(), t(key), t("rename-hint")),
                None => format!("{}\n{}", source.kind.label(), t("rename-hint")),
            };
            let response = ui
                .add(
                    egui::Label::new(RichText::new(shown).font(fonts::semibold(13.0)))
                        .truncate()
                        .sense(Sense::click()),
                )
                .on_hover_cursor(egui::CursorIcon::Text)
                .on_hover_text(hint);
            if response.clicked() {
                self.title_edit = Some(super::TitleEdit {
                    source: source.id,
                    name: source.name.clone(),
                    text: source.name.clone(),
                    focused: false,
                });
            }
            return;
        };
        let response = ui.add(
            egui::TextEdit::singleline(&mut edit.text)
                .font(fonts::semibold(13.0))
                .desired_width(ui.available_width()),
        );
        if !edit.focused {
            response.request_focus();
            edit.focused = true;
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.title_edit = None;
        } else if response.lost_focus() {
            self.finish_title_edit();
        }
    }

    /// Renames the element to the edited title, if it changed.
    pub(super) fn finish_title_edit(&mut self) {
        let Some(edit) = self.title_edit.take() else {
            return;
        };
        let name = edit.text.trim();
        if !name.is_empty() && name != edit.name {
            self.run(Command::SourceUpdate {
                source: Ref::from(edit.source),
                name: Some(name.to_owned()),
                kind: None,
            });
        }
    }

    /// A layer: Transform, its text style, Properties, then the element's
    /// settings, folded.
    fn item_inspector(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        live: &LiveState,
        item: &SceneItem,
    ) {
        let Some(source) = project.sources.get(&item.source) else {
            return;
        };
        kit::section(ui, "transform", t("transform"), true, |ui| {
            self.transform_rows(ui, project, source, item);
        });
        if text_style::is_text(&source.kind) {
            // FB-56: "Shows" (the timer or video) heads the TIMER section.
            let mut kind = None;
            let mut shows = |ui: &mut egui::Ui| kind = shows_row(ui, project, source);
            let commands = text_style::editor(
                ui,
                &source.kind,
                &source.props,
                Some(&item.overrides),
                text_style::Target::Item {
                    item: item.id,
                    source: source.id,
                },
                Some(("style-timer", &mut shows)),
            );
            for command in commands {
                self.run(command);
            }
            if let Some(kind) = kind {
                self.set_kind(source, kind);
            }
        }
        self.properties(ui, source, Some(item));
        kit::section(ui, "layer-element", t("element-section"), false, |ui| {
            self.element_settings(ui, project, live, source);
        });
        // FB-56: PER THEME, its own foldable section, last.
        self.theme_files(ui, project, source);
    }

    /// An element picked in the library: its settings, text style and
    /// properties.
    fn source_inspector(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        live: &LiveState,
        source: &Source,
    ) {
        ui.add_space(2.0);
        self.element_settings(ui, project, live, source);
        if text_style::is_text(&source.kind) {
            let mut kind = None;
            let mut shows = |ui: &mut egui::Ui| kind = shows_row(ui, project, source);
            let commands = text_style::editor(
                ui,
                &source.kind,
                &source.props,
                None,
                text_style::Target::Source(source.id),
                Some(("style-timer", &mut shows)),
            );
            for command in commands {
                self.run(command);
            }
            if let Some(kind) = kind {
                self.set_kind(source, kind);
            }
        }
        self.properties(ui, source, None);
        // FB-56: PER THEME, its own foldable section, last.
        self.theme_files(ui, project, source);
    }

    /// What belongs to the element, so to every layer of it: its file,
    /// input, video, slides, timer and scale.
    fn element_settings(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        live: &LiveState,
        source: &Source,
    ) {
        self.media_file(ui, source);
        self.element_scale(ui, source);
        self.live_input(ui, source);
        self.live_sound(ui, source);
        self.video_controls(ui, project, live, source);
        self.slideshow(ui, live, source);
        if matches!(source.kind, SourceKind::Text) {
            self.text_url(ui, source);
        }
    }

    // ── Transform ───────────────────────────────────────────────────────

    /// Position, size, rotation, align, scale, opacity and hide after.
    fn transform_rows(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        source: &Source,
        item: &SceneItem,
    ) {
        let w = kit::controls_width(ui.available_width());
        let field = ((w - 6.0 * 2.0 - 18.0) / 2.0).floor();
        let id = |what: &str| egui::Id::unique(("transform", item.id, what));
        let place = Num::whole(-100_000.0, 100_000.0);
        let size = Num::whole(1.0, 100_000.0);
        let mut transform = item.transform;
        let mut changed = false;

        kit::row(ui, None, t("position"), |ui| {
            if let Some(v) =
                kit::axis_field(ui, id("x"), "X", f64::from(transform.x), &place, field)
            {
                transform.x = v as f32;
                changed = true;
            }
            ui.allocate_exact_size(vec2(18.0, CONTROL_HEIGHT), Sense::hover());
            if let Some(v) =
                kit::axis_field(ui, id("y"), "Y", f64::from(transform.y), &place, field)
            {
                transform.y = v as f32;
                changed = true;
            }
        });
        let keep = self.keeps_shape(item, source);
        kit::row(ui, None, t("size"), |ui| {
            if let Some(v) =
                kit::axis_field(ui, id("w"), "W", f64::from(transform.width), &size, field)
            {
                let v = v as f32;
                if keep && transform.width > 0.0 {
                    transform.height = (transform.height * v / transform.width).max(1.0).round();
                }
                transform.width = v;
                changed = true;
            }
            let chain = kit::icon_button_with(
                ui,
                Sym::Link,
                t("keep-proportions"),
                IconLook {
                    colour: Some(if keep {
                        palette::accent()
                    } else {
                        palette::TEXT_DIM.gamma_multiply(0.6)
                    }),
                    size: vec2(18.0, CONTROL_HEIGHT),
                    ..IconLook::default()
                },
            );
            if chain.clicked() {
                self.keep_shape.insert(item.id, !keep);
            }
            if let Some(v) =
                kit::axis_field(ui, id("h"), "H", f64::from(transform.height), &size, field)
            {
                let v = v as f32;
                if keep && transform.height > 0.0 {
                    transform.width = (transform.width * v / transform.height).max(1.0).round();
                }
                transform.height = v;
                changed = true;
            }
        });
        let turn = Num::whole(-360.0, 360.0).decimals(1).suffix("°");
        kit::row(ui, None, t("rotation"), |ui| {
            if let Some(v) = kit::axis_field(
                ui,
                id("r"),
                "↻",
                f64::from(transform.rotation),
                &turn,
                field,
            ) {
                transform.rotation = v as f32;
                changed = true;
            }
        });
        if changed {
            self.run(item_update(item.id, |u| {
                if let Command::ItemUpdate { transform: t, .. } = u {
                    *t = Some(transform);
                }
            }));
        }

        let (_, align) = kit::row(ui, None, t("align-layers"), |ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let mut picked = None;
            for (i, (sym, how, hint)) in [
                (Sym::AlignLeft, AlignTo::Left, "align-layer-left"),
                (Sym::AlignCentre, AlignTo::Centre, "align-layer-centre"),
                (Sym::AlignRight, AlignTo::Right, "align-layer-right"),
                (Sym::AlignTop, AlignTo::Top, "align-layer-top"),
                (Sym::AlignMiddle, AlignTo::Middle, "align-layer-middle"),
                (Sym::AlignBottom, AlignTo::Bottom, "align-layer-bottom"),
            ]
            .into_iter()
            .enumerate()
            {
                if i == 3 {
                    ui.add_space(8.0);
                }
                if kit::icon_button(ui, sym, t(hint)).clicked() {
                    picked = Some(how);
                }
            }
            picked
        });
        if let Some(how) = align {
            self.align_layers(project, item, how);
        }

        if shows_picture(&source.kind) {
            self.scale_row(ui, source, item, w);
        }

        kit::row(ui, None, t("opacity"), |ui| {
            let mut opacity = None;
            if let Some(v) = kit::opacity_slider(ui, item.opacity, w - 6.0 - 58.0) {
                opacity = Some(v);
            }
            let percent = Num::whole(0.0, 100.0).suffix(" %");
            if let Some(v) = kit::number(
                ui,
                id("opacity"),
                (f64::from(item.opacity) * 100.0).round(),
                &percent,
                58.0,
            ) {
                opacity = Some(v as f32 / 100.0);
            }
            if let Some(opacity) = opacity {
                self.run(item_update(item.id, |u| {
                    if let Command::ItemUpdate { opacity: o, .. } = u {
                        *o = Some(opacity);
                    }
                }));
            }
        });
        self.hide_after_row(ui, item);
    }

    /// Whether W and H keep the layer's shape (the chain): on for pictures
    /// until switched off, off for the rest.
    fn keeps_shape(&self, item: &SceneItem, source: &Source) -> bool {
        self.keep_shape.get(&item.id).copied().unwrap_or(matches!(
            source.kind,
            SourceKind::Image { .. } | SourceKind::Video { .. }
        ))
    }

    /// Lines up the picked layers of this layer's scene with each other, or
    /// this layer alone with its screen (or slide).
    fn align_layers(&mut self, project: &Project, item: &SceneItem, how: AlignTo) {
        let (boxes, canvas) = if let Some((screen, scene, _)) = project.item(item.id) {
            let Some(screen_def) = project.screen(screen) else {
                return;
            };
            let picked = self.picks.layers_in((screen, scene));
            let items = screen_def
                .instances
                .get(&scene)
                .map_or(&[][..], |i| i.items.as_slice());
            let boxes: Vec<(ItemId, Transform)> = if picked.contains(&item.id) {
                items
                    .iter()
                    .filter(|i| picked.contains(&i.id))
                    .map(|i| (i.id, i.transform))
                    .collect()
            } else {
                vec![(item.id, item.transform)]
            };
            let canvas = screen_def.canvas;
            (boxes, (canvas.width as f32, canvas.height as f32))
        } else if let Some((show, _, _)) = project.slide_item(item.id) {
            let Some(SourceKind::Slideshow(show)) = project.sources.get(&show).map(|s| &s.kind)
            else {
                return;
            };
            (
                vec![(item.id, item.transform)],
                (show.size.width as f32, show.size.height as f32),
            )
        } else {
            return;
        };
        let commands: Vec<Command> = aligned(&boxes, canvas, how)
            .into_iter()
            .map(|(id, transform)| {
                item_update(id, |u| {
                    if let Command::ItemUpdate { transform: t, .. } = u {
                        *t = Some(transform);
                    }
                })
            })
            .collect();
        match commands.len() {
            0 => {}
            1 => {
                for command in commands {
                    self.run(command);
                }
            }
            _ => {
                self.run_batch(commands);
            }
        }
    }

    /// Scale (FB-44): Fit, Fill or Stretch for this layer, and for an
    /// image or video Reset to Original.
    fn scale_row(&mut self, ui: &mut egui::Ui, source: &Source, item: &SceneItem, w: f32) {
        let current = match effective(&source.props, &item.overrides, keys::FIT) {
            Some((PropValue::Text(fit), _)) => fit.clone(),
            _ => keys::FIT_STRETCH.to_owned(),
        };
        let picture = matches!(
            source.kind,
            SourceKind::Image { .. } | SourceKind::Video { .. }
        );
        let set_here = item.overrides.contains(keys::FIT);
        let (action, (picked, reset)) = kit::row(ui, Some((set_here, true)), t("scale"), |ui| {
            let width = if picture { w - 30.0 } else { w };
            let picked = scale_choice(ui, &current, width);
            let reset =
                picture && kit::icon_button(ui, Sym::Reset, t("reset-original-hint")).clicked();
            (picked, reset)
        });
        if let Some(value) = picked {
            self.run(Command::ItemSetOverride {
                item: item.id,
                key: keys::FIT.to_owned(),
                value: PropValue::Text(value.to_owned()),
            });
        }
        if reset {
            let snap = self.engine.snapshot();
            self.reset_to_original(&snap.project, item);
        }
        if let Some(action) = action {
            self.dot_action(action, source, item, keys::FIT, PropValue::Text(current));
        }
    }

    /// The element's own Scale (FB-44), for its layers without their own.
    fn element_scale(&mut self, ui: &mut egui::Ui, source: &Source) {
        if !shows_picture(&source.kind) {
            return;
        }
        let current = match source.props.get(keys::FIT) {
            Some(PropValue::Text(fit)) => fit.clone(),
            _ => keys::FIT_STRETCH.to_owned(),
        };
        let w = kit::controls_width(ui.available_width());
        let (_, picked) = kit::row(ui, None, t("scale"), |ui| scale_choice(ui, &current, w));
        if let Some(value) = picked {
            self.run(Command::SourceSetProp {
                source: Ref::from(source.id),
                key: keys::FIT.to_owned(),
                value: PropValue::Text(value.to_owned()),
            });
        }
    }

    /// Hide after x seconds (FB-36): the layer fades out a while after its
    /// scene went on air, for a banner on the livestream.
    fn hide_after_row(&mut self, ui: &mut egui::Ui, item: &SceneItem) {
        use probs_core::model::HideAfter;
        let mut new = item.hide_after;
        kit::row(ui, None, t("hide-after"), |ui| {
            let mut on = new.is_some();
            if ui
                .checkbox(&mut on, "")
                .on_hover_text(t("hide-after-hint"))
                .changed()
            {
                new = on.then_some(HideAfter {
                    after_ms: 30_000,
                    fade_ms: 1000,
                });
            }
            if let Some(hide) = &mut new {
                let id = egui::Id::unique(("hide-after", item.id));
                let after = Num::whole(0.5, 3600.0).decimals(1).suffix(" s");
                if let Some(v) = kit::number(ui, id, hide.after_ms as f64 / 1000.0, &after, 58.0) {
                    hide.after_ms = (v * 1000.0).round() as u64;
                }
                ui.label(RichText::new(t("hide-after-fade")).color(palette::TEXT_DIM));
                let fade = Num::whole(0.0, 10.0).decimals(1).suffix(" s").step(0.1);
                if let Some(v) = kit::number(
                    ui,
                    id.with("fade"),
                    hide.fade_ms as f64 / 1000.0,
                    &fade,
                    58.0,
                ) {
                    hide.fade_ms = (v * 1000.0).round() as u64;
                }
            }
        });
        if new != item.hide_after {
            self.run(Command::ItemSetHideAfter {
                item: item.id,
                hide_after: new,
            });
        }
    }

    // ── Properties ──────────────────────────────────────────────────────

    /// The element's other values, each in a named row: on a layer with
    /// the override dot. Nothing when there are none.
    fn properties(&mut self, ui: &mut egui::Ui, source: &Source, item: Option<&SceneItem>) {
        let styled = text_style::is_text(&source.kind);
        let keys: Vec<String> = source
            .props
            .0
            .keys()
            .chain(item.iter().flat_map(|i| i.overrides.0.keys()))
            .filter(|k| !styled || !text_style::STYLE_KEYS.contains(&k.as_str()))
            .filter(|k| !FEED_KEYS.contains(&k.as_str()))
            // Scale has its own row (FB-44).
            .filter(|k| k.as_str() != keys::FIT)
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if keys.is_empty() {
            return;
        }
        kit::section(ui, "properties", t("properties"), true, |ui| {
            let w = kit::controls_width(ui.available_width());
            for key in keys {
                let (value, origin) = match item {
                    Some(item) => match effective(&source.props, &item.overrides, &key) {
                        Some((value, origin)) => (value.clone(), origin),
                        None => continue,
                    },
                    None => match source.props.get(&key) {
                        Some(value) => (value.clone(), Origin::Inherited),
                        None => continue,
                    },
                };
                let dot = item.map(|_| (origin == Origin::Overridden, true));
                let id = egui::Id::unique(("property", source.id, item.map(|i| i.id), &key));
                let (action, new) = kit::row(ui, dot, &property_label(&key), |ui| {
                    prop_editor_wide(ui, id, &value, w)
                });
                if let Some(new) = new {
                    self.run(match item {
                        Some(item) => Command::ItemSetOverride {
                            item: item.id,
                            key: key.clone(),
                            value: new,
                        },
                        None => Command::SourceSetProp {
                            source: Ref::from(source.id),
                            key: key.clone(),
                            value: new,
                        },
                    });
                }
                if let (Some(action), Some(item)) = (action, item) {
                    self.dot_action(action, source, item, &key, value);
                }
            }
        });
    }

    /// The override dot's menu on a layer's row: back to the element's
    /// value, or the layer's value for every layer.
    fn dot_action(
        &mut self,
        action: DotAction,
        source: &Source,
        item: &SceneItem,
        key: &str,
        value: PropValue,
    ) {
        let reset = Command::ItemResetOverride {
            item: item.id,
            key: key.to_owned(),
        };
        match action {
            DotAction::Reset => {
                self.run(reset);
            }
            DotAction::UseEverywhere => {
                self.run(Command::Batch {
                    commands: vec![
                        Command::SourceSetProp {
                            source: Ref::from(source.id),
                            key: key.to_owned(),
                            value,
                        },
                        reset,
                    ],
                });
            }
        }
    }

    /// The element's file: its name, a warning sign when it isn't there
    /// (FB-50), and a button to pick another.
    pub(super) fn media_file(&mut self, ui: &mut egui::Ui, source: &Source) {
        let Some((path, kind)) = FileKind::of(&source.kind) else {
            return;
        };
        // FB-50: the path stays as it is; a sign says when no file is
        // there (or it can't be read), its tooltip says why. Images have
        // the loader's status; a video or sound file is looked up here
        // (one file, while the inspector shows it).
        let missing = || {
            Some(tf(
                "media-missing-at",
                &[("path", &path.display().to_string())],
            ))
        };
        let warning = match self.media_status.get(path) {
            Some(MediaStatus::Missing) => missing(),
            Some(MediaStatus::Loading) => None,
            Some(status) => status_warning(status),
            None if !path.as_os_str().is_empty() && !path.exists() => missing(),
            None => None,
        };
        let w = kit::controls_width(ui.available_width());
        let (_, change) = kit::row(ui, None, t("file"), |ui| {
            let name = path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            );
            let room = w - 30.0 - if warning.is_some() { 24.0 } else { 0.0 };
            ui.allocate_ui(vec2(room, CONTROL_HEIGHT), |ui| {
                ui.set_width(room);
                ui.add(egui::Label::new(name).truncate())
                    .on_hover_text(path.display().to_string());
            });
            if let Some(warning) = &warning {
                super::icons::warning(ui, warning);
            }
            kit::icon_button(ui, Sym::Folder, t("change-file")).clicked()
        });
        if change && let Some(new) = pick_media(kind) {
            let looping = matches!(
                source.kind,
                SourceKind::Video { looping: true, .. } | SourceKind::Audio { looping: true, .. }
            );
            let mut new_kind = kind.source(new, looping);
            // FB-29: a new file keeps how it ends, not the old trim.
            if let (SourceKind::Video { playback: old, .. }, SourceKind::Video { playback, .. }) =
                (&source.kind, &mut new_kind)
            {
                playback.end = old.end;
                playback.end_fade_ms = old.end_fade_ms;
            }
            self.run(Command::SourceUpdate {
                source: Ref::from(source.id),
                name: None,
                kind: Some(new_kind),
            });
        }
    }
}

/// Scale: Fit, Fill or Stretch (FB-44) as a segmented pill `width` wide.
/// Returns the one clicked, if it changed.
fn scale_choice(ui: &mut egui::Ui, current: &str, width: f32) -> Option<&'static str> {
    let (fit, fill, stretch) = (t("scale-fit"), t("scale-fill"), t("scale-stretch"));
    kit::segmented(
        ui,
        Some(current),
        &[
            (keys::FIT_CONTAIN, Seg::Text(fit)),
            (keys::FIT_COVER, Seg::Text(fill)),
            (keys::FIT_STRETCH, Seg::Text(stretch)),
        ],
        Some(width),
    )
    .map(|picked| match picked {
        p if p == keys::FIT_CONTAIN => keys::FIT_CONTAIN,
        p if p == keys::FIT_COVER => keys::FIT_COVER,
        _ => keys::FIT_STRETCH,
    })
}

/// A property's row label: its name in words, not its key.
fn property_label(key: &str) -> String {
    match key {
        keys::TEXT => t("property-text").to_owned(),
        keys::COLOR => t("property-colour").to_owned(),
        other => {
            let words = other.replace('_', " ");
            let mut chars = words.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
    }
}

/// What an element of `kind` does, for the title's tooltip (FB-12).
fn kind_hint(kind: &SourceKind) -> Option<&'static str> {
    Some(match kind {
        SourceKind::Timer { .. } => "timer-element-hint",
        SourceKind::Clock => "clock-element-hint",
        SourceKind::StageMessage => "message-element-hint",
        SourceKind::LyricsCurrent => "lyrics-current-element-hint",
        SourceKind::LyricsNext => "lyrics-next-element-hint",
        SourceKind::BibleVerse => "bible-verse-element-hint",
        SourceKind::BibleReference => "bible-reference-element-hint",
        SourceKind::Audio { .. } => "audio-element-hint",
        SourceKind::Video { .. } => "video-hint",
        SourceKind::Camera { .. } => "camera-element-hint",
        SourceKind::ScreenCapture { .. } => "capture-element-hint",
        SourceKind::NdiIn { .. } => "ndi-element-hint",
        SourceKind::NoInput { .. } => "live-video-element-hint",
        SourceKind::LiveSound { .. } => "live-sound-element-hint",
        _ => return None,
    })
}

/// The layers in `boxes` moved as `how` says: one alone against the
/// `canvas`, several against the outline around all of them. Only the
/// ones that move are returned.
pub(super) fn aligned(
    boxes: &[(ItemId, Transform)],
    canvas: (f32, f32),
    how: AlignTo,
) -> Vec<(ItemId, Transform)> {
    let (left, top, right, bottom) = if boxes.len() == 1 {
        (0.0, 0.0, canvas.0, canvas.1)
    } else {
        boxes.iter().fold(
            (f32::MAX, f32::MAX, f32::MIN, f32::MIN),
            |(l, t, r, b), (_, x)| {
                (
                    l.min(x.x),
                    t.min(x.y),
                    r.max(x.x + x.width),
                    b.max(x.y + x.height),
                )
            },
        )
    };
    boxes
        .iter()
        .filter_map(|(id, old)| {
            let mut new = *old;
            match how {
                AlignTo::Left => new.x = left,
                AlignTo::Centre => new.x = ((left + right - old.width) / 2.0).round(),
                AlignTo::Right => new.x = right - old.width,
                AlignTo::Top => new.y = top,
                AlignTo::Middle => new.y = ((top + bottom - old.height) / 2.0).round(),
                AlignTo::Bottom => new.y = bottom - old.height,
            }
            (new != *old).then_some((*id, new))
        })
        .collect()
}

/// "Shows": the timer a timer element shows, or the video a video
/// countdown counts (FB-56: a row of the TIMER section). Returns the
/// element's kind with the new pick.
fn shows_row(ui: &mut egui::Ui, project: &Project, source: &Source) -> Option<SourceKind> {
    let mut picked = None;
    match &source.kind {
        SourceKind::Timer { timer } => {
            kit::row(ui, None, t("timer-shows"), |ui| {
                let current = project
                    .timers
                    .get(timer)
                    .map_or(t("timer-missing"), |t| t.name.as_str());
                egui::ComboBox::from_id_salt(("timer-of", source.id))
                    .selected_text(current)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for other in super::timers_by_name(project) {
                            if ui
                                .selectable_label(other.id == *timer, &other.name)
                                .clicked()
                            {
                                picked = Some(SourceKind::Timer { timer: other.id });
                            }
                        }
                    });
            });
        }
        SourceKind::VideoCountdown { video } => {
            kit::row(ui, None, t("timer-shows"), |ui| {
                let current = match video {
                    None => t("countdown-any"),
                    Some(video) => project
                        .sources
                        .get(video)
                        .map_or(t("countdown-video-missing"), |s| s.name.as_str()),
                };
                egui::ComboBox::from_id_salt(("countdown-of", source.id))
                    .selected_text(current)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        if ui
                            .selectable_label(video.is_none(), t("countdown-any"))
                            .on_hover_text(t("countdown-any-hint"))
                            .clicked()
                        {
                            picked = Some(SourceKind::VideoCountdown { video: None });
                        }
                        for other in super::video::videos(project) {
                            if ui
                                .selectable_label(*video == Some(other.id), &other.name)
                                .clicked()
                            {
                                picked = Some(SourceKind::VideoCountdown {
                                    video: Some(other.id),
                                });
                            }
                        }
                    });
            });
        }
        _ => {}
    }
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    fn layer(x: f32, y: f32, width: f32, height: f32) -> Transform {
        Transform {
            x,
            y,
            width,
            height,
            ..Transform::default()
        }
    }

    #[test]
    fn one_layer_aligns_to_its_screen() {
        let id = ItemId::new();
        let boxes = [(id, layer(100.0, 50.0, 400.0, 200.0))];
        let canvas = (1920.0, 1080.0);
        let at = |how| {
            aligned(&boxes, canvas, how)
                .first()
                .map(|(_, t)| (t.x, t.y))
        };
        assert_eq!(at(AlignTo::Left), Some((0.0, 50.0)));
        assert_eq!(at(AlignTo::Centre), Some((760.0, 50.0)));
        assert_eq!(at(AlignTo::Right), Some((1520.0, 50.0)));
        assert_eq!(at(AlignTo::Top), Some((100.0, 0.0)));
        assert_eq!(at(AlignTo::Middle), Some((100.0, 440.0)));
        assert_eq!(at(AlignTo::Bottom), Some((100.0, 880.0)));
    }

    #[test]
    fn several_layers_align_to_their_outline_and_only_movers_change() {
        let (a, b) = (ItemId::new(), ItemId::new());
        let boxes = [
            (a, layer(100.0, 100.0, 200.0, 100.0)),
            (b, layer(500.0, 300.0, 100.0, 50.0)),
        ];
        let canvas = (1920.0, 1080.0);
        // The outline runs from x 100 to 600 and y 100 to 350.
        let left = aligned(&boxes, canvas, AlignTo::Left);
        assert_eq!(left.len(), 1, "a is already at the left edge");
        assert_eq!((left[0].0, left[0].1.x), (b, 100.0));
        let right = aligned(&boxes, canvas, AlignTo::Right);
        assert_eq!(right, vec![(a, layer(400.0, 100.0, 200.0, 100.0))]);
        let middle = aligned(&boxes, canvas, AlignTo::Middle);
        let ys: Vec<f32> = middle.iter().map(|(_, t)| t.y).collect();
        assert_eq!(ys, vec![175.0, 200.0]);
    }

    #[test]
    fn properties_are_named_in_words() {
        assert_eq!(property_label(keys::TEXT), t("property-text"));
        assert_eq!(property_label("my_value"), "My value");
    }
}
