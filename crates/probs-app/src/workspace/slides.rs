//! A slideshow's slides (FB-10). The Inspector shows where a slideshow is,
//! its controls and settings, its slides as tiles with their picture
//! (FB-10b; a click shows one, a double-click edits a designed one, a drag
//! reorders) and the selected slide's own time, transition and content. A designed slide is edited like a scene, in the
//! canvas editor at the slideshow's size.

use std::path::Path;
use std::time::Duration;

use egui::{Align, Color32, Layout, RichText, Sense, vec2};
use probs_core::Snapshot;
use probs_core::clock;
use probs_core::command::{Command, Ref};
use probs_core::ids::{ItemId, SlideId, SourceId};
use probs_core::live::{LiveState, MIN_SLIDE_MS, SlideStep, slide_index};
use probs_core::model::{Project, SceneItem, Size, Source, SourceKind};
use probs_core::slideshow::{Slide, SlideContent, SlideTime, Slideshow};
use probs_render::thread::{EditTarget, MAX_SLIDE_THUMBS};

use super::{
    EditorAction, LAYER_ICONS, Rename, RenameTarget, Workspace, drop, drop_index, drop_target,
    icons, item_name, item_update, pick_images, section, status_warning, transition_editor,
    transition_summary,
};
use crate::canvas_editor::CanvasEditor;
use crate::fonts;
use crate::i18n::{t, tf};
use crate::theme::palette;

/// A slide tile's narrowest width, in points: as many as fit go in a row.
const TILE_MIN_WIDTH: f32 = 104.0;

/// What one slide tile shows.
struct SlideTile {
    index: usize,
    images: Option<usize>,
    shown: bool,
    texture: Option<egui::TextureId>,
    /// The picture's size (the caption goes below).
    size: egui::Vec2,
}

/// A slide dragged in the Inspector's list, to reorder it.
#[derive(Clone, Copy)]
struct SlideDrag(SlideId);

/// A layer dragged in a slide's layer list, to restack it.
#[derive(Clone, Copy)]
struct SlideLayerDrag(ItemId);

/// A slide's name: its own, else its folder's, its image's or "Slide n".
pub(crate) fn slide_name(slide: &Slide, index: usize) -> String {
    slide.label(index)
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
}

/// "5 s", "Until video ends" or the show's interval, for a slide's row.
fn time_label(show: &Slideshow, slide: &Slide) -> String {
    let seconds = |ms: u32| format!("{} {}", f64::from(ms) / 1000.0, t("seconds-unit"));
    match slide.time {
        SlideTime::Show => seconds(show.interval_ms),
        SlideTime::Ms(ms) => seconds(ms),
        SlideTime::UntilVideoEnds => t("slide-time-video-short").to_owned(),
    }
}

/// What a slide is: designed (and how many layers), or how many images.
fn content_label(slide: &Slide, images: Option<usize>) -> String {
    match &slide.content {
        SlideContent::Designed { items } => tf("slide-kind-designed", &[("count", &items.len())]),
        SlideContent::Folder { .. } => match images {
            Some(count) => tf("slide-kind-folder", &[("count", &count)]),
            None => t("slide-kind-folder-unknown").to_owned(),
        },
        SlideContent::Images { files } => tf("slideshow-count", &[("count", &files.len())]),
    }
}

/// Whether a slideshow is on some screen's program now.
fn on_air(project: &Project, live: &LiveState, source: SourceId) -> bool {
    project.screens.iter().any(|screen| {
        live.screen(screen.id)
            .program
            .and_then(|scene| screen.instances.get(&scene))
            .is_some_and(|i| i.items.iter().any(|i| i.visible && i.source == source))
    })
}

impl Workspace {
    /// A slideshow in the Inspector: where it is, Previous / Play / Next,
    /// its size, interval and transition, its slides and the selected
    /// slide's settings.
    pub(super) fn slideshow(&mut self, ui: &mut egui::Ui, live: &LiveState, source: &Source) {
        let SourceKind::Slideshow(show) = &source.kind else {
            return;
        };
        let id = Ref::from(source.id);
        let facts = live.slide_facts.get(&source.id);
        let steps = show.timeline(facts);
        let now = clock::now_ms();
        let state = live.slideshow(source.id);
        let pos = state.at(now, &steps);
        if pos.next_change_ms != u64::MAX {
            let wait = pos.next_change_ms.saturating_sub(now).clamp(16, 60_000);
            ui.ctx().request_repaint_after(Duration::from_millis(wait));
        }
        let current: Option<SlideStep> = slide_index(pos.current, steps.len()).map(|i| steps[i]);

        // Where it is.
        match current {
            Some(step) => {
                let slide = &show.slides[step.slide];
                let image = probs_render::slide_image(show, &step, &self.slide_folders);
                let mut name = slide_name(slide, step.slide);
                if let Some(path) = image.filter(|_| !matches!(slide.content, SlideContent::Images { ref files } if files.len() == 1)) {
                    name = format!("{name} · {}", file_name(path));
                }
                ui.label(tf(
                    "slideshow-slide",
                    &[
                        ("n", &(step.slide + 1)),
                        ("count", &show.slides.len()),
                        ("name", &name),
                    ],
                ));
                if let Some(warning) = image
                    .and_then(|p| self.media_status.get(p))
                    .and_then(status_warning)
                {
                    ui.label(RichText::new(warning).small().color(palette::WARN));
                }
            }
            None => {
                let why = if show.slides.is_empty() {
                    t("slideshow-no-slides")
                } else {
                    t("slideshow-nothing")
                };
                ui.label(RichText::new(why).small().color(palette::WARN));
            }
        }
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!steps.is_empty(), |ui| {
                if ui.button(t("slideshow-previous")).clicked() {
                    self.run(Command::SlideshowPrevious { source: id.clone() });
                }
                let (label, command) = if state.playing {
                    (
                        t("slideshow-pause"),
                        Command::SlideshowPause { source: id.clone() },
                    )
                } else {
                    (
                        t("slideshow-play"),
                        Command::SlideshowPlay { source: id.clone() },
                    )
                };
                if ui.button(label).clicked() {
                    self.run(command);
                }
                if ui.button(t("slideshow-next")).clicked() {
                    self.run(Command::SlideshowNext { source: id.clone() });
                }
            });
        });
        ui.add_space(6.0);
        self.slideshow_settings(ui, source.id, show);

        // The slides.
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            section(
                ui,
                &tf("slideshow-slides", &[("count", &show.slides.len())]),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new("+").strong(), |ui| {
                    self.add_slide_menu(ui, source.id, None);
                })
                .response
                .on_hover_text(t("slide-add-hint"));
            });
        });
        if show.slides.is_empty() {
            ui.label(
                RichText::new(t("slideshow-no-slides-hint"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
        }
        let shown = current.map(|s| s.slide);
        // Tiles with their picture (FB-10b), drawn by the render thread for
        // the slideshow shown here; rows past MAX_SLIDE_THUMBS.
        self.tiles_shown = Some(source.id);
        self.slide_tile_grid(ui, source.id, show, facts, shown);
        for index in MAX_SLIDE_THUMBS..show.slides.len() {
            let images = facts
                .and_then(|f| f.images.get(&show.slides[index].id))
                .copied();
            self.slide_row(ui, source.id, show, index, images, shown == Some(index));
        }

        // The selected slide.
        let selected = self
            .selected_slide
            .filter(|(s, _)| *s == source.id)
            .and_then(|(_, slide)| show.slide(slide));
        if let Some(slide) = selected {
            self.slide_settings(ui, source.id, show, slide);
        }
    }

    /// The slide size, the time each slide shows and how slides change.
    fn slideshow_settings(&mut self, ui: &mut egui::Ui, source: SourceId, show: &Slideshow) {
        let mut size = show.size;
        let mut interval = f64::from(show.interval_ms) / 1000.0;
        let mut transition = show.transition;
        let (mut resized, mut timed, mut changed) = (false, false, false);
        egui::Grid::new(("slideshow-settings", source))
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(RichText::new(t("slideshow-size")).color(palette::TEXT_DIM))
                    .on_hover_text(t("slideshow-size-hint"));
                ui.horizontal(|ui| {
                    resized |= ui
                        .add(egui::DragValue::new(&mut size.width).range(16..=7680))
                        .changed();
                    ui.label("×");
                    resized |= ui
                        .add(egui::DragValue::new(&mut size.height).range(16..=4320))
                        .changed();
                });
                ui.end_row();
                ui.label(RichText::new(t("slideshow-interval")).color(palette::TEXT_DIM));
                timed |= ui
                    .add(
                        egui::DragValue::new(&mut interval)
                            .range(f64::from(MIN_SLIDE_MS) / 1000.0..=3600.0)
                            .speed(0.1)
                            .suffix(format!(" {}", t("seconds-unit"))),
                    )
                    .changed();
                ui.end_row();
                ui.label(RichText::new(t("slideshow-transition")).color(palette::TEXT_DIM));
                ui.vertical(|ui| changed |= transition_editor(ui, &mut transition));
                ui.end_row();
            });
        if resized || timed || changed {
            self.run(Command::SlideshowUpdate {
                source: Ref::from(source),
                size: resized.then_some(Size {
                    width: size.width.max(16),
                    height: size.height.max(16),
                }),
                interval_ms: timed.then(|| (interval * 1000.0).round() as u32),
                transition: changed.then_some(transition),
            });
        }
    }

    /// The first slides as tiles, as many to a row as fit (FB-10b).
    fn slide_tile_grid(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        facts: Option<&probs_core::live::SlideFacts>,
        shown: Option<usize>,
    ) {
        let count = show.slides.len().min(MAX_SLIDE_THUMBS);
        if count == 0 {
            return;
        }
        let gap = 6.0;
        let width = ui.available_width().max(100.0);
        let columns = (((width + gap) / (TILE_MIN_WIDTH + gap)).floor() as usize).clamp(1, 6);
        let tile = (width - gap * (columns - 1) as f32) / columns as f32;
        let aspect = show.size.height.max(1) as f32 / show.size.width.max(1) as f32;
        let picture = (tile * aspect).clamp(20.0, tile * 2.0);
        let textures = self
            .slide_tiles
            .as_ref()
            .filter(|(s, _)| *s == source)
            .map(|(_, t)| t.clone())
            .unwrap_or_default();
        for row in (0..count).collect::<Vec<_>>().chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &index in row {
                    let images = facts
                        .and_then(|f| f.images.get(&show.slides[index].id))
                        .copied();
                    let texture = textures.get(&show.slides[index].id).copied();
                    let tile = SlideTile {
                        index,
                        images,
                        shown: shown == Some(index),
                        texture,
                        size: vec2(tile, picture),
                    };
                    self.slide_tile(ui, source, show, &tile);
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
    }

    /// One slide tile: its picture with its number, its name and time; the
    /// one shown has a red edge, the selected one a blue edge.
    fn slide_tile(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        tile: &SlideTile,
    ) {
        let index = tile.index;
        let slide = &show.slides[index];
        let selected = self.selected_slide == Some((source, slide.id));
        let caption = 30.0;
        let (rect, response) = ui.allocate_exact_size(
            vec2(tile.size.x, tile.size.y + caption),
            Sense::click_and_drag(),
        );
        let picture = egui::Rect::from_min_size(rect.min, tile.size);
        let painter = ui.painter_at(rect.expand(2.0));
        painter.rect_filled(picture, 3.0, Color32::BLACK);
        if let Some(texture) = tile.texture {
            painter.image(
                texture,
                picture,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        let (edge, width) = if tile.shown {
            (palette::LIVE, 2.0)
        } else if selected {
            (palette::ACCENT, 2.0)
        } else if response.hovered() {
            (palette::TEXT_DIM, 1.0)
        } else {
            (palette::BORDER, 1.0)
        };
        painter.rect_stroke(
            picture,
            3.0,
            egui::Stroke::new(width, edge),
            egui::StrokeKind::Inside,
        );
        // Its number, top left.
        let number = (index + 1).to_string();
        let galley =
            painter.layout_no_wrap(number, egui::FontId::proportional(11.0), Color32::WHITE);
        let badge =
            egui::Rect::from_min_size(picture.min + vec2(4.0, 4.0), galley.size() + vec2(8.0, 2.0));
        painter.rect_filled(
            badge,
            3.0,
            if tile.shown {
                palette::LIVE
            } else {
                Color32::from_black_alpha(170)
            },
        );
        painter.galley(badge.min + vec2(4.0, 1.0), galley, Color32::WHITE);
        // Its name and time.
        let mut name = RichText::new(slide_name(slide, index)).small();
        if tile.shown || selected {
            name = name.strong();
        }
        let below =
            egui::Rect::from_min_max(egui::pos2(rect.left(), picture.bottom() + 2.0), rect.max);
        let mut caption_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(below)
                .layout(Layout::top_down(Align::Min)),
        );
        caption_ui.spacing_mut().item_spacing.y = 0.0;
        caption_ui.add(egui::Label::new(name).truncate().selectable(false));
        caption_ui.add(
            egui::Label::new(
                RichText::new(time_label(show, slide))
                    .small()
                    .color(palette::TEXT_DIM),
            )
            .truncate()
            .selectable(false),
        );
        let designed = matches!(slide.content, SlideContent::Designed { .. });
        let hint = if designed {
            t("slide-row-hint-designed")
        } else {
            t("slide-row-hint")
        };
        let response = response.on_hover_text(format!(
            "{} · {}\n{}",
            content_label(slide, tile.images),
            time_label(show, slide),
            hint
        ));
        // Drag to reorder: before or after the tile, by which half.
        response.dnd_set_drag_payload(SlideDrag(slide.id));
        if response.dnd_hover_payload::<SlideDrag>().is_some()
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
        {
            let after = pointer.x > picture.center().x;
            let x = if after {
                rect.right() + 3.0
            } else {
                rect.left() - 3.0
            };
            ui.painter().vline(
                x,
                picture.y_range(),
                egui::Stroke::new(2.0, palette::ACCENT),
            );
            if let Some(dragged) = response.dnd_release_payload::<SlideDrag>()
                && let Some(from) = show.slides.iter().position(|s| s.id == dragged.0)
            {
                let to = drop_index(from, index, after);
                if to != from {
                    self.run(Command::SlideshowSlideMove {
                        source: Ref::from(source),
                        slide: dragged.0,
                        to,
                    });
                }
            }
        }
        self.slide_clicks(&response, source, show, index);
    }

    /// A click on a slide shows it and selects it; a double-click edits a
    /// designed one; right-click opens its menu.
    fn slide_clicks(
        &mut self,
        response: &egui::Response,
        source: SourceId,
        show: &Slideshow,
        index: usize,
    ) {
        let slide = &show.slides[index];
        if response.clicked() {
            self.selected_slide = Some((source, slide.id));
            let facts = self
                .engine
                .snapshot()
                .live
                .slide_facts
                .get(&source)
                .cloned();
            if let Some(step) = show.first_step(index, facts.as_ref()) {
                self.run(Command::SlideshowGoTo {
                    source: Ref::from(source),
                    slide: step,
                    name: None,
                });
            }
        }
        if response.double_clicked() && matches!(slide.content, SlideContent::Designed { .. }) {
            self.open_slide_editor(source, slide.id);
        }
        response.context_menu(|ui| self.slide_menu(ui, source, slide));
    }

    /// One slide in the Inspector's list: its number, name, kind and time;
    /// the one shown is marked. For slides past the tiles.
    fn slide_row(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        index: usize,
        images: Option<usize>,
        shown: bool,
    ) {
        let slide = &show.slides[index];
        let selected = self.selected_slide == Some((source, slide.id));
        let designed = matches!(slide.content, SlideContent::Designed { .. });
        let detail = format!(
            "{} · {}",
            content_label(slide, images),
            time_label(show, slide)
        );
        ui.horizontal(|ui| {
            let (mark, _) = ui.allocate_exact_size(vec2(8.0, 8.0), Sense::hover());
            if shown {
                ui.painter()
                    .circle_filled(mark.center(), 3.5, palette::LIVE);
            }
            let detail_width = 110.0;
            let width = (ui.available_width() - detail_width).max(40.0);
            let mut text = RichText::new(format!("{}. {}", index + 1, slide_name(slide, index)));
            if shown {
                text = text.strong();
            }
            let response = ui
                .allocate_ui_with_layout(
                    vec2(width, ui.spacing().interact_size.y),
                    Layout::left_to_right(Align::Center),
                    |ui| ui.add(egui::Button::selectable(selected, text).truncate()),
                )
                .inner
                .interact(Sense::drag());
            let response = if designed {
                response.on_hover_text(t("slide-row-hint-designed"))
            } else {
                response.on_hover_text(t("slide-row-hint"))
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add(
                    egui::Label::new(RichText::new(detail).small().color(palette::TEXT_DIM))
                        .truncate()
                        .selectable(false),
                );
            });

            // Drag to reorder; the list runs first to last, top down.
            response.dnd_set_drag_payload(SlideDrag(slide.id));
            if let Some(below) = drop_target::<SlideDrag>(ui, &response)
                && let Some(dragged) = response.dnd_release_payload::<SlideDrag>()
                && let Some(from) = show.slides.iter().position(|s| s.id == dragged.0)
            {
                let to = drop_index(from, index, below);
                if to != from {
                    self.run(Command::SlideshowSlideMove {
                        source: Ref::from(source),
                        slide: dragged.0,
                        to,
                    });
                }
            }
            self.slide_clicks(&response, source, show, index);
        });
    }

    /// A slide's right-click menu.
    fn slide_menu(&mut self, ui: &mut egui::Ui, source: SourceId, slide: &Slide) {
        let id = Ref::from(source);
        if matches!(slide.content, SlideContent::Designed { .. })
            && ui.button(t("slide-edit")).clicked()
        {
            self.open_slide_editor(source, slide.id);
            ui.close();
        }
        if ui.button(t("rename")).clicked() {
            self.rename = Some(Rename {
                target: RenameTarget::Slide(source, slide.id),
                text: slide.name.clone().unwrap_or_default(),
            });
            ui.close();
        }
        if ui.button(t("slide-duplicate")).clicked() {
            let reply = self.run(Command::SlideshowSlideDuplicate {
                source: id.clone(),
                slide: slide.id,
            });
            if let Some(copy) = reply.and_then(|r| r.created).and_then(|c| c.parse().ok()) {
                self.selected_slide = Some((source, copy));
            }
            ui.close();
        }
        if !matches!(slide.content, SlideContent::Designed { .. })
            && ui.button(t("slide-change-content")).clicked()
        {
            ui.close();
            self.change_slide_content(source, slide);
        }
        ui.separator();
        if ui.button(t("slide-delete")).clicked() {
            self.run(Command::SlideshowSlideRemove {
                source: id,
                slide: slide.id,
            });
            if self.selected_slide == Some((source, slide.id)) {
                self.selected_slide = None;
            }
            ui.close();
        }
    }

    /// Picks another folder or other images for a folder or images slide.
    fn change_slide_content(&mut self, source: SourceId, slide: &Slide) {
        let content = match &slide.content {
            SlideContent::Folder { .. } => rfd::FileDialog::new()
                .pick_folder()
                .map(|folder| SlideContent::Folder { folder }),
            SlideContent::Images { .. } => {
                pick_images().map(|files| SlideContent::Images { files })
            }
            SlideContent::Designed { .. } => None,
        };
        if let Some(content) = content {
            self.run(Command::SlideshowSlideUpdate {
                source: Ref::from(source),
                slide: slide.id,
                name: None,
                time: None,
                transition: None,
                show_transition: false,
                content: Some(content),
            });
        }
    }

    /// The + of the slides: an empty designed slide (opened in the editor),
    /// a folder's images or picked images; at `at`, else at the end.
    fn add_slide_menu(&mut self, ui: &mut egui::Ui, source: SourceId, at: Option<usize>) {
        let content = if ui.button(t("slide-add-empty")).clicked() {
            Some(None)
        } else if ui.button(t("slide-add-folder")).clicked() {
            ui.close();
            rfd::FileDialog::new()
                .pick_folder()
                .map(|folder| Some(SlideContent::Folder { folder }))
        } else if ui.button(t("slide-add-images")).clicked() {
            ui.close();
            pick_images().map(|files| Some(SlideContent::Images { files }))
        } else {
            None
        };
        let Some(content) = content else {
            return;
        };
        ui.close();
        let empty = content.is_none();
        let reply = self.run(Command::SlideshowSlideAdd {
            source: Ref::from(source),
            content,
            at,
        });
        if let Some(slide) = reply.and_then(|r| r.created).and_then(|c| c.parse().ok()) {
            self.selected_slide = Some((source, slide));
            if empty {
                self.open_slide_editor(source, slide);
            }
        }
    }

    /// The selected slide's name, time, transition and content.
    fn slide_settings(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        slide: &Slide,
    ) {
        let Some(index) = show.slides.iter().position(|s| s.id == slide.id) else {
            return;
        };
        ui.add_space(8.0);
        section(
            ui,
            &tf(
                "slide-settings",
                &[("n", &(index + 1)), ("name", &slide_name(slide, index))],
            ),
        );
        let designed = matches!(slide.content, SlideContent::Designed { .. });
        let mut time = slide.time;
        let mut own_transition = slide.transition.is_some();
        let mut transition = show.transition_of(slide);
        let (mut timed, mut changed) = (false, false);
        egui::Grid::new(("slide-settings", slide.id))
            .num_columns(2)
            .show(ui, |ui| {
                ui.label(RichText::new(t("slide-time")).color(palette::TEXT_DIM));
                ui.vertical(|ui| {
                    let show_time = tf(
                        "slide-time-show",
                        &[(
                            "seconds",
                            &format!(
                                "{} {}",
                                f64::from(show.interval_ms) / 1000.0,
                                t("seconds-unit")
                            ),
                        )],
                    );
                    timed |= ui
                        .radio_value(&mut time, SlideTime::Show, show_time)
                        .changed();
                    let own = matches!(time, SlideTime::Ms(_));
                    if ui.radio(own, t("slide-time-own")).clicked() && !own {
                        time = SlideTime::Ms(show.interval_ms);
                        timed = true;
                    }
                    if let SlideTime::Ms(ms) = &mut time {
                        let mut seconds = f64::from(*ms) / 1000.0;
                        if ui
                            .add(
                                egui::DragValue::new(&mut seconds)
                                    .range(f64::from(MIN_SLIDE_MS) / 1000.0..=3600.0)
                                    .speed(0.1)
                                    .suffix(format!(" {}", t("seconds-unit"))),
                            )
                            .changed()
                        {
                            *ms = (seconds * 1000.0).round() as u32;
                            timed = true;
                        }
                    }
                    if designed {
                        timed |= ui
                            .radio_value(
                                &mut time,
                                SlideTime::UntilVideoEnds,
                                t("slide-time-video"),
                            )
                            .on_hover_text(t("slide-time-video-hint"))
                            .changed();
                    }
                });
                ui.end_row();
                ui.label(RichText::new(t("slide-transition")).color(palette::TEXT_DIM));
                ui.vertical(|ui| {
                    let show_transition = tf(
                        "slide-transition-show",
                        &[("summary", &transition_summary(&show.transition))],
                    );
                    if ui.radio(!own_transition, show_transition).clicked() && own_transition {
                        own_transition = false;
                        changed = true;
                    }
                    if ui
                        .radio(own_transition, t("slide-transition-own"))
                        .clicked()
                        && !own_transition
                    {
                        own_transition = true;
                        changed = true;
                    }
                    if own_transition {
                        changed |= transition_editor(ui, &mut transition);
                    }
                });
                ui.end_row();
                ui.label(RichText::new(t("slide-shows")).color(palette::TEXT_DIM));
                ui.horizontal(|ui| match &slide.content {
                    SlideContent::Designed { items } => {
                        ui.label(tf("slide-kind-designed", &[("count", &items.len())]));
                        if ui.small_button(t("slide-edit")).clicked() {
                            self.open_slide_editor(source, slide.id);
                        }
                    }
                    SlideContent::Folder { folder } => {
                        ui.label(file_name(folder))
                            .on_hover_text(folder.display().to_string());
                        if ui.small_button(t("change-file")).clicked() {
                            self.change_slide_content(source, slide);
                        }
                    }
                    SlideContent::Images { files } => {
                        ui.label(tf("slideshow-count", &[("count", &files.len())]));
                        if ui.small_button(t("change-file")).clicked() {
                            self.change_slide_content(source, slide);
                        }
                    }
                });
                ui.end_row();
            });
        if let SlideContent::Folder { folder } = &slide.content
            && !folder.is_dir()
        {
            ui.label(
                RichText::new(t("slideshow-folder-missing"))
                    .small()
                    .color(palette::WARN),
            );
        }
        if timed || changed {
            self.run(Command::SlideshowSlideUpdate {
                source: Ref::from(source),
                slide: slide.id,
                name: None,
                time: timed.then_some(time),
                transition: (changed && own_transition).then_some(transition),
                show_transition: changed && !own_transition,
                content: None,
            });
        }
    }

    // ── The canvas editor of a designed slide ─────────────────────────

    /// The canvas editor on a designed slide: a header, the slide's layers
    /// on the left and the canvas, at the slideshow's size.
    pub(super) fn slide_editor_panel(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        source: SourceId,
        slide: SlideId,
    ) {
        let project = &snap.project;
        let found = project.sources.get(&source).and_then(|s| match &s.kind {
            SourceKind::Slideshow(show) => show
                .slides
                .iter()
                .position(|sl| sl.id == slide)
                .filter(|i| matches!(show.slides[*i].content, SlideContent::Designed { .. }))
                .map(|i| (s, show, i)),
            _ => None,
        });
        let Some((element, show, index)) = found else {
            self.canvas_editor = None;
            return;
        };
        let current = &show.slides[index];
        let now = clock::now_ms();
        let live = on_air(project, &snap.live, source)
            && probs_core::live::slides_on_air(show, source, &snap.live, now)
                .iter()
                .any(|(i, _)| *i == index);
        // The designed slides before and after, to step through them.
        let designed: Vec<SlideId> = show
            .slides
            .iter()
            .filter(|s| matches!(s.content, SlideContent::Designed { .. }))
            .map(|s| s.id)
            .collect();
        let at = designed.iter().position(|id| *id == slide).unwrap_or(0);
        let mut close = false;
        let mut go = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("edit-slide-title")).font(fonts::semibold(15.0)));
            ui.label(
                RichText::new(format!(
                    "{} · {}. {} · {}×{}",
                    element.name,
                    index + 1,
                    slide_name(current, index),
                    show.size.width,
                    show.size.height
                ))
                .color(palette::TEXT_DIM),
            );
            if live {
                ui.label(
                    RichText::new(t("edit-canvas-on-air"))
                        .small()
                        .color(Color32::WHITE)
                        .background_color(palette::LIVE),
                )
                .on_hover_text(t("edit-slide-on-air-hint"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("done")).clicked() {
                    close = true;
                }
                if ui
                    .add_enabled(at + 1 < designed.len(), egui::Button::new("›"))
                    .on_hover_text(t("edit-slide-next"))
                    .clicked()
                {
                    go = designed.get(at + 1).copied();
                }
                if ui
                    .add_enabled(at > 0, egui::Button::new("‹"))
                    .on_hover_text(t("edit-slide-previous"))
                    .clicked()
                {
                    go = at.checked_sub(1).and_then(|i| designed.get(i)).copied();
                }
                if let Some(editor) = &mut self.canvas_editor {
                    ui.checkbox(&mut editor.snapping, t("edit-canvas-snap"))
                        .on_hover_text(t("edit-canvas-snap-hint"));
                    ui.checkbox(&mut editor.safe_areas, t("edit-canvas-safe-areas"))
                        .on_hover_text(t("edit-canvas-safe-areas-hint"));
                }
            });
        });
        ui.add_space(6.0);

        let items = current.items();
        let selected = self
            .selected_item
            .filter(|id| items.iter().any(|i| i.id == *id));
        let mut area = ui.available_rect_before_wrap();
        let footer = egui::Rect::from_min_max(egui::pos2(area.min.x, area.max.y - 18.0), area.max);
        area.max.y = footer.min.y - 4.0;
        let layers = egui::Rect::from_min_size(area.min, vec2(200.0, area.height()));
        area.min.x = layers.max.x + 8.0;
        ui.scope_builder(egui::UiBuilder::new().max_rect(layers), |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| self.slide_layers(ui, snap, source, slide, items));
        });
        let target = EditTarget::Slide(source, slide);
        let texture = self
            .editor_canvas
            .filter(|(t, _)| *t == target)
            .map(|(_, texture)| texture);
        let canvas = [show.size.width, show.size.height];
        self.file_drop_zone(ui, area, drop::DropTarget::Slide(source, slide));
        let actions = match &mut self.canvas_editor {
            Some(editor) => editor.show(ui, area, canvas, items, texture, selected, &[]),
            None => Vec::new(),
        };
        let mut updates = Vec::new();
        for action in actions {
            match action {
                EditorAction::Select(item) => {
                    self.selected_item = item;
                    self.selected_source = None;
                    self.picks.layers.clear();
                }
                EditorAction::Update(item, transform) => {
                    updates.push(Command::ItemUpdate {
                        item,
                        name: None,
                        transform: Some(transform),
                        opacity: None,
                        visible: None,
                        locked: None,
                        blend: None,
                    });
                }
            }
        }
        self.run_batch(updates);
        let hint = match selected.and_then(|id| items.iter().find(|i| i.id == id)) {
            Some(item) => {
                let t = item.transform;
                format!(
                    "X {:.0} · Y {:.0} · {:.0} × {:.0} · {:.1}°",
                    t.x, t.y, t.width, t.height, t.rotation,
                )
            }
            None => t("edit-canvas-help").to_owned(),
        };
        ui.painter().text(
            footer.left_center(),
            egui::Align2::LEFT_CENTER,
            hint,
            egui::FontId::proportional(11.0),
            palette::TEXT_DIM,
        );
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let dragging = self
            .canvas_editor
            .as_ref()
            .is_some_and(CanvasEditor::dragging);
        if close || (escape && !dragging && !ui.ctx().egui_wants_keyboard_input()) {
            self.canvas_editor = None;
        } else if let Some(next) = go {
            self.selected_slide = Some((source, next));
            self.open_slide_editor(source, next);
        }
    }

    /// A designed slide's layers, top of the stack first, with a + to add
    /// one; library elements dropped here are placed on the slide.
    fn slide_layers(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        source: SourceId,
        slide: SlideId,
        items: &[SceneItem],
    ) {
        let project = &snap.project;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("layers")).small().color(palette::TEXT_DIM));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new("+").strong(), |ui| {
                    self.add_layer_menu(ui, snap, EditTarget::Slide(source, slide));
                })
                .response
                .on_hover_text(t("add-layer-hint"));
            });
        });
        let frame = egui::Frame::NONE.inner_margin(egui::Margin::same(2));
        let (zone, dropped) = ui.dnd_drop_zone::<SourceId, ()>(frame, |ui| {
            ui.set_min_size(vec2(ui.available_width(), 120.0));
            if items.is_empty() {
                ui.label(
                    RichText::new(t("drop-elements-here"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
            for (index, item) in items.iter().enumerate().rev() {
                self.slide_layer_row(ui, project, item, index, items);
            }
        });
        if let Some(element) = dropped {
            self.place(EditTarget::Slide(source, slide), *element);
        }
        self.file_drop_zone(
            ui,
            zone.response.rect,
            drop::DropTarget::Slide(source, slide),
        );
    }

    /// One layer of a designed slide: its name, eye and lock; a drag
    /// restacks it.
    fn slide_layer_row(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        item: &SceneItem,
        index: usize,
        items: &[SceneItem],
    ) {
        let name = item_name(project, item);
        ui.horizontal(|ui| {
            let name_width = (ui.available_width() - LAYER_ICONS).max(24.0);
            let mut text = RichText::new(&name);
            if !item.visible {
                text = text.color(palette::TEXT_DIM);
            }
            let response = ui
                .allocate_ui_with_layout(
                    vec2(name_width, ui.spacing().interact_size.y),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.add(
                            egui::Button::selectable(self.selected_item == Some(item.id), text)
                                .truncate(),
                        )
                    },
                )
                .inner
                .interact(Sense::drag())
                .on_hover_text(&name);
            let mut toggled: Option<(Option<bool>, Option<bool>)> = None;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let lock_hint = if item.locked { t("unlock") } else { t("lock") };
                if icons::toggle(ui, lock_hint, |p, rect, hovered| {
                    icons::lock(p, rect, item.locked, hovered);
                })
                .clicked()
                {
                    toggled = Some((None, Some(!item.locked)));
                }
                let eye_hint = if item.visible {
                    t("hide-layers")
                } else {
                    t("show-layers")
                };
                if icons::toggle(ui, eye_hint, |p, rect, hovered| {
                    icons::eye(p, rect, item.visible, hovered);
                })
                .clicked()
                {
                    toggled = Some((Some(!item.visible), None));
                }
            });
            if let Some((visible, locked)) = toggled {
                self.run(item_update(item.id, |u| {
                    if let Command::ItemUpdate {
                        visible: v,
                        locked: l,
                        ..
                    } = u
                    {
                        *v = visible;
                        *l = locked;
                    }
                }));
            }
            response.dnd_set_drag_payload(SlideLayerDrag(item.id));
            if let Some(below) = drop_target::<SlideLayerDrag>(ui, &response)
                && let Some(dragged) = response.dnd_release_payload::<SlideLayerDrag>()
                && let Some(from) = items.iter().position(|i| i.id == dragged.0)
            {
                let index = drop_index(from, index, !below);
                if index != from {
                    self.run(Command::ItemMove {
                        item: dragged.0,
                        index,
                    });
                }
            }
            if response.clicked() {
                self.selected_item = Some(item.id);
                self.selected_source = None;
                self.picks.layers.clear();
            }
            response.context_menu(|ui| {
                if let Some(element) = project.sources.get(&item.source)
                    && ui.button(t("rename")).clicked()
                {
                    self.rename = Some(Rename {
                        target: RenameTarget::Source(element.id),
                        text: element.name.clone(),
                    });
                    ui.close();
                }
                self.layer_format_menu(ui, project, item.id);
                ui.separator();
                if ui
                    .add_enabled(
                        index + 1 < items.len(),
                        egui::Button::new(t("bring-forward")),
                    )
                    .clicked()
                {
                    self.run(Command::ItemMove {
                        item: item.id,
                        index: index + 1,
                    });
                }
                if ui
                    .add_enabled(index > 0, egui::Button::new(t("send-backward")))
                    .clicked()
                {
                    self.run(Command::ItemMove {
                        item: item.id,
                        index: index - 1,
                    });
                }
                ui.separator();
                if ui.button(t("remove-layer")).clicked() {
                    self.run(Command::ItemRemove { item: item.id });
                    self.selected_item = None;
                    ui.close();
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn slides_are_named_by_their_content() {
        let designed = Slide::new(SlideContent::Designed { items: Vec::new() });
        assert_eq!(slide_name(&designed, 2), "Slide 3");
        let folder = Slide::new(SlideContent::Folder {
            folder: PathBuf::from("/media/Announcements"),
        });
        assert_eq!(slide_name(&folder, 0), "Announcements");
        let one = Slide::new(SlideContent::Images {
            files: vec![PathBuf::from("/a/welcome.png")],
        });
        assert_eq!(slide_name(&one, 0), "welcome.png");
        let named = Slide {
            name: Some("Coffee".into()),
            ..designed
        };
        assert_eq!(slide_name(&named, 0), "Coffee");
        let show = Slideshow::new(vec![named.clone()]);
        assert_eq!(time_label(&show, &named), "5 s");
        assert_eq!(content_label(&folder, Some(12)), "Folder · 12 images");
        assert_eq!(content_label(&folder, None), "Folder");
    }
}
