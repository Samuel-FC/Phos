//! A slideshow's slides (FB-10, slideshow feedback). Every slide is a mini
//! scene: designed from empty, or made from an image (a slide per image of
//! picked images, or of a folder the slideshow follows). The Inspector
//! shows where a slideshow is, its controls and settings, its slides as
//! tiles with their picture (FB-10b; a click shows one, a double-click
//! edits it, a drag reorders), the folders it follows and the selected
//! slide's own time and transition. Edit Slideshow opens the slideshow
//! editor: the canvas editor at the slideshow's size, the slide's layers
//! and, below them, its slides.

use std::path::Path;
use std::time::Duration;

use egui::{Align, Color32, Layout, RichText, Sense, vec2};
use phos_core::Snapshot;
use phos_core::clock;
use phos_core::command::{Command, Ref};
use phos_core::ids::{ItemId, SlideId, SourceId};
use phos_core::live::{LiveState, MIN_SLIDE_MS, SlideStep, slide_index};
use phos_core::model::{
    Project, SceneItem, Size, Source, SourceKind, TransitionKind, TransitionSpec,
};
use phos_core::slideshow::{Slide, SlideContent, SlideTime, Slideshow};
use phos_media::MediaStatus;
use phos_render::thread::{EditTarget, MAX_SLIDE_THUMBS};

use super::{
    EditorAction, LAYER_ICONS, Rename, RenameTarget, Workspace, drop, drop_index, drop_target,
    icons, item_name, item_update, pick_images, status_warning,
};
use crate::canvas_editor::CanvasEditor;
use crate::fonts;
use crate::i18n::{t, tf};
use crate::kit::{self, IconLook, Num};
use crate::symbols::Sym;
use crate::theme::palette;

/// A slide tile's narrowest width, in points: as many as fit go in a row.
const TILE_MIN_WIDTH: f32 = 104.0;

/// The slideshow editor's left column: the slide's layers over its slides.
const EDITOR_COLUMN: f32 = 200.0;

/// What one slide tile shows.
struct SlideTile {
    index: usize,
    shown: bool,
    texture: Option<egui::TextureId>,
    /// The picture's size (the caption goes below).
    size: egui::Vec2,
}

/// Where slide tiles are: in rows in the Inspector, or in a column in the
/// slideshow editor (a click there edits the slide instead of showing it).
#[derive(Clone, Copy, PartialEq, Eq)]
enum TilePlace {
    Inspector,
    Editor,
}

/// A slide dragged in the Inspector's list, to reorder it.
#[derive(Clone, Copy)]
struct SlideDrag(SlideId);

/// A layer dragged in a slide's layer list, to restack it.
#[derive(Clone, Copy)]
struct SlideLayerDrag(ItemId);

/// A slide's name: its own, else its image's or "Slide n".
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

/// What a slide is made from: a followed folder's image, an image, or
/// (designed from empty) how many layers it has.
fn content_label(slide: &Slide) -> String {
    match &slide.image {
        Some(image) if image.followed => tf(
            "slide-kind-followed",
            &[
                (
                    "folder",
                    &image.file.parent().map(file_name).unwrap_or_default(),
                ),
                ("file", &file_name(&image.file)),
            ],
        ),
        Some(image) => tf("slide-kind-image", &[("file", &file_name(&image.file))]),
        None => tf("slide-kind-designed", &[("count", &slide.items().len())]),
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
    /// "Edit Slideshow…" for a slideshow element, in a right-click menu.
    pub(super) fn edit_slideshow_button(&mut self, ui: &mut egui::Ui, source: &Source) {
        if matches!(source.kind, SourceKind::Slideshow(_))
            && ui.button(t("edit-slideshow")).clicked()
        {
            self.edit_slideshow(source.id);
            ui.close();
        }
    }

    /// Opens the slideshow editor on the selected slide, else the one
    /// shown, else the first; a slideshow without slides gets an empty one.
    pub(super) fn edit_slideshow(&mut self, source: SourceId) {
        let snap = self.engine.snapshot();
        let Some(SourceKind::Slideshow(show)) = snap.project.sources.get(&source).map(|s| &s.kind)
        else {
            return;
        };
        let selected = self
            .selected_slide
            .filter(|(s, id)| *s == source && show.slide(*id).is_some())
            .map(|(_, id)| id);
        let shown = || {
            let steps = show.timeline(snap.live.slide_facts.get(&source));
            let pos = snap.live.slideshow(source).at(clock::now_ms(), &steps);
            slide_index(pos.current, steps.len()).map(|i| show.slides[steps[i].slide].id)
        };
        let slide = selected
            .or_else(shown)
            .or_else(|| show.slides.first().map(|s| s.id))
            .or_else(|| {
                self.run(Command::SlideshowSlideAdd {
                    source: Ref::from(source),
                    content: None,
                    at: None,
                })
                .and_then(|r| r.created)
                .and_then(|c| c.parse().ok())
            });
        if let Some(slide) = slide {
            self.open_slide_editor(source, slide);
        }
    }

    /// What to warn about on a slide: its image is missing (a followed
    /// folder's image that went, or a file that can't be read).
    fn slide_warning(&self, show: &Slideshow, slide: &Slide) -> Option<String> {
        let image = slide.image.as_ref()?;
        if image.followed {
            let name = file_name(&image.file);
            let gone = show.follows.iter().any(|f| {
                image.file.parent() == Some(f.folder.as_path()) && !f.known.contains(&name)
            });
            if gone {
                return Some(t("media-missing").to_owned());
            }
        }
        self.media_status
            .get(&image.file)
            .filter(|s| !matches!(s, MediaStatus::Loading))
            .and_then(status_warning)
    }

    /// A slideshow in the Inspector: where it is, Previous / Play / Next,
    /// Edit Slideshow, its size, interval and transition, its slides, the
    /// folders it follows and the selected slide's settings.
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
        let editing = matches!(
            self.editor_target(),
            Some(EditTarget::Slide(s, _)) if s == source.id
        );

        // FB-56: one SLIDESHOW section: the controls as icons, then its
        // settings in labelled rows.
        kit::section(ui, "slideshow", t("kind-slideshow"), true, |ui| {
            kit::row(ui, None, t("slideshow-now"), |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let look = IconLook {
                    filled: true,
                    size: vec2(28.0, 22.0),
                    enabled: !steps.is_empty(),
                    ..IconLook::default()
                };
                if kit::icon_button_with(ui, Sym::Previous, t("slideshow-previous"), look).clicked()
                {
                    self.run(Command::SlideshowPrevious { source: id.clone() });
                }
                let (sym, label, command) = if state.playing {
                    (
                        Sym::Pause,
                        t("slideshow-pause"),
                        Command::SlideshowPause { source: id.clone() },
                    )
                } else {
                    (
                        Sym::Play,
                        t("slideshow-play"),
                        Command::SlideshowPlay { source: id.clone() },
                    )
                };
                if kit::icon_button_with(ui, sym, label, look).clicked() {
                    self.run(command);
                }
                if kit::icon_button_with(ui, Sym::Next, t("slideshow-next"), look).clicked() {
                    self.run(Command::SlideshowNext { source: id.clone() });
                }
                // Where it is.
                ui.add_space(4.0);
                match current {
                    Some(step) => {
                        ui.label(
                            RichText::new(tf(
                                "slideshow-slide",
                                &[("n", &(step.slide + 1)), ("count", &show.slides.len())],
                            ))
                            .color(palette::TEXT_DIM),
                        );
                        if let Some(warning) = self.slide_warning(show, &show.slides[step.slide]) {
                            kit::icon(ui, Sym::Warning, 12.0, palette::WARN).on_hover_text(warning);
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
            });
            self.slideshow_settings(ui, source.id, show);
        });

        // The slides (in the slideshow editor while it is open).
        if !editing {
            let title = tf("slideshow-slides", &[("count", &show.slides.len())]);
            // The body is drawn after, as the header's + and pencil need
            // the workspace too.
            let open = kit::section_with(
                ui,
                "slideshow-slides",
                &title,
                true,
                |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let look = IconLook {
                        size: vec2(22.0, 20.0),
                        ..IconLook::default()
                    };
                    kit::icon_menu(ui, Sym::Plus, t("slide-add-hint"), look, |ui| {
                        self.add_slide_menu(ui, source.id, None, TilePlace::Inspector);
                    });
                    // FB-56: Edit Slideshow is a pencil by the +.
                    if kit::icon_button_with(ui, Sym::Pencil, t("edit-slideshow-hint"), look)
                        .clicked()
                    {
                        self.edit_slideshow(source.id);
                    }
                },
                |_| (),
            )
            .is_some();
            if open {
                self.slide_tiles(ui, source.id, show, current.map(|s| s.slide));
            }
        }
        if editing {
            self.followed_folders(ui, source.id, show);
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

    /// The SLIDES section's body: the tiles, rows past the first ones, and
    /// the folders it follows.
    fn slide_tiles(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        shown: Option<usize>,
    ) {
        if show.slides.is_empty() {
            ui.label(
                RichText::new(t("slideshow-no-slides-hint"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
        }
        // Tiles with their picture (FB-10b), drawn by the render thread
        // for the slideshow shown here; rows past MAX_SLIDE_THUMBS.
        self.tiles_shown = Some(source);
        self.slide_tile_grid(ui, source, show, shown);
        for index in MAX_SLIDE_THUMBS..show.slides.len() {
            self.slide_row(ui, source, show, index, shown == Some(index));
        }
        self.followed_folders(ui, source, show);
    }

    /// The folders a slideshow follows: their new images join as slides.
    fn followed_folders(&mut self, ui: &mut egui::Ui, source: SourceId, show: &Slideshow) {
        if show.follows.is_empty() {
            return;
        }
        ui.add_space(6.0);
        for followed in &show.follows {
            ui.horizontal(|ui| {
                let name = file_name(&followed.folder);
                ui.label(
                    RichText::new(tf("slideshow-follows", &[("name", &name)]))
                        .small()
                        .color(palette::TEXT_DIM),
                )
                .on_hover_text(format!(
                    "{}\n{}",
                    followed.folder.display(),
                    t("slideshow-follows-hint")
                ));
                if !followed.folder.is_dir() {
                    ui.label(
                        RichText::new(t("slideshow-folder-missing"))
                            .small()
                            .color(palette::WARN),
                    );
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button(t("slideshow-unfollow"))
                        .on_hover_text(t("slideshow-unfollow-hint"))
                        .clicked()
                    {
                        self.run(Command::SlideshowUnfollow {
                            source: Ref::from(source),
                            folder: followed.folder.clone(),
                        });
                    }
                });
            });
        }
    }

    /// The slide size, the time each slide shows and how slides change,
    /// in labelled rows (FB-56).
    fn slideshow_settings(&mut self, ui: &mut egui::Ui, source: SourceId, show: &Slideshow) {
        let id = |what: &str| egui::Id::unique(("slideshow", source, what));
        let width = kit::controls_width(ui.available_width());
        let mut size = show.size;
        let mut transition = show.transition;
        let (mut resized, mut interval, mut changed) = (false, None, false);
        let pixels = Num::whole(16.0, 7680.0);
        kit::row(ui, None, t("slideshow-size"), |ui| {
            let field = ((width - 6.0 * 2.0 - 10.0) / 2.0).floor().min(80.0);
            if let Some(v) = kit::number(ui, id("w"), f64::from(size.width), &pixels, field) {
                size.width = v as u32;
                resized = true;
            }
            ui.label(RichText::new("×").color(palette::TEXT_DIM));
            let tall = Num {
                max: 4320.0,
                ..pixels
            };
            if let Some(v) = kit::number(ui, id("h"), f64::from(size.height), &tall, field) {
                size.height = v as u32;
                resized = true;
            }
        });
        kit::row(ui, None, t("slideshow-interval"), |ui| {
            let num = seconds_num(f64::from(MIN_SLIDE_MS) / 1000.0, 3600.0);
            interval = kit::number(
                ui,
                id("interval"),
                f64::from(show.interval_ms) / 1000.0,
                &num,
                70.0,
            );
        });
        kit::row(ui, None, t("slideshow-transition"), |ui| {
            if let Some(kind) = transition_pill(ui, Some(transition.kind), false, width) {
                if let Some(kind) = kind {
                    transition.kind = kind;
                }
                changed = true;
            }
        });
        changed |= transition_details(ui, id("transition"), &mut transition);
        if resized || interval.is_some() || changed {
            self.run(Command::SlideshowUpdate {
                source: Ref::from(source),
                size: resized.then_some(Size {
                    width: size.width.max(16),
                    height: size.height.max(16),
                }),
                interval_ms: interval.map(|v| (v * 1000.0).round() as u32),
                transition: changed.then_some(transition),
            });
        }
    }

    /// The textures of the slide tiles of `source`, as the render thread
    /// last drew them.
    fn tile_textures(
        &self,
        source: SourceId,
    ) -> std::collections::HashMap<SlideId, egui::TextureId> {
        self.slide_tiles
            .as_ref()
            .filter(|(s, _)| *s == source)
            .map(|(_, t)| t.clone())
            .unwrap_or_default()
    }

    /// The first slides as tiles, as many to a row as fit (FB-10b).
    fn slide_tile_grid(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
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
        let textures = self.tile_textures(source);
        for row in (0..count).collect::<Vec<_>>().chunks(columns) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for &index in row {
                    let tile = SlideTile {
                        index,
                        shown: shown == Some(index),
                        texture: textures.get(&show.slides[index].id).copied(),
                        size: vec2(tile, picture),
                    };
                    self.slide_tile(ui, source, show, &tile, TilePlace::Inspector);
                }
            });
            ui.add_space(gap - ui.spacing().item_spacing.y);
        }
    }

    /// One slide tile: its picture with its number, its name and time (or
    /// what is wrong with it); the one shown has a red edge, the selected
    /// (or edited) one a blue edge.
    fn slide_tile(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        tile: &SlideTile,
        place: TilePlace,
    ) {
        let index = tile.index;
        let slide = &show.slides[index];
        let selected = self.selected_slide == Some((source, slide.id));
        // FB-56: the number badge only, no name or time under it.
        let (rect, response) = ui.allocate_exact_size(tile.size, Sense::click_and_drag());
        if self.scroll_to_slide == Some(slide.id) {
            response.scroll_to_me(Some(Align::Center));
            self.scroll_to_slide = None;
        }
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
        let (edge, width) = if tile.shown && place == TilePlace::Inspector {
            (palette::LIVE, 2.0)
        } else if selected {
            (palette::accent(), 2.0)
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
        // Its number, top left (red while it is the one shown).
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
        // What is wrong with it: an amber sign, top right.
        if let Some(warning) = self.slide_warning(show, slide) {
            let at = egui::Rect::from_min_size(
                egui::pos2(picture.right() - 20.0, picture.top() + 4.0),
                vec2(16.0, 16.0),
            );
            painter.rect_filled(at, 3.0, Color32::from_black_alpha(170));
            crate::symbols::paint(ui.ctx(), &painter, at, Sym::Warning, 11.0, palette::WARN);
            ui.interact(
                at,
                egui::Id::unique(("slide-warning", slide.id)),
                Sense::hover(),
            )
            .on_hover_text(warning);
        }
        let hint = match place {
            TilePlace::Inspector => t("slide-row-hint"),
            TilePlace::Editor => t("slide-list-hint"),
        };
        let response = response.on_hover_text(format!(
            "{}\n{} · {}\n{}",
            tf("slide-number", &[("n", &(index + 1))]),
            content_label(slide),
            time_label(show, slide),
            hint
        ));
        // Drag to reorder: before or after the tile, by which half (left
        // and right in rows, above and below in the editor's column).
        response.dnd_set_drag_payload(SlideDrag(slide.id));
        if response.dnd_hover_payload::<SlideDrag>().is_some()
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
        {
            let stroke = egui::Stroke::new(2.0, palette::accent());
            let after = match place {
                TilePlace::Inspector => {
                    let after = pointer.x > picture.center().x;
                    let x = if after {
                        rect.right() + 3.0
                    } else {
                        rect.left() - 3.0
                    };
                    ui.painter().vline(x, picture.y_range(), stroke);
                    after
                }
                TilePlace::Editor => {
                    let after = pointer.y > rect.center().y;
                    let y = if after {
                        rect.bottom() + 3.0
                    } else {
                        rect.top() - 3.0
                    };
                    ui.painter().hline(rect.x_range(), y, stroke);
                    after
                }
            };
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
        self.slide_clicks(&response, source, show, index, place);
    }

    /// In the Inspector, a click on a slide shows it and selects it and a
    /// double-click edits it; in the slideshow editor a click edits it.
    /// Right-click opens its menu.
    fn slide_clicks(
        &mut self,
        response: &egui::Response,
        source: SourceId,
        show: &Slideshow,
        index: usize,
        place: TilePlace,
    ) {
        let slide = &show.slides[index];
        if response.clicked() {
            match place {
                TilePlace::Inspector => {
                    self.selected_slide = Some((source, slide.id));
                    self.show_slide(source, show, index);
                }
                TilePlace::Editor => self.open_slide_editor(source, slide.id),
            }
        }
        if response.double_clicked() && place == TilePlace::Inspector {
            self.open_slide_editor(source, slide.id);
        }
        response.context_menu(|ui| self.slide_menu(ui, source, show, index, place));
    }

    /// Shows a slide on air (the slideshow jumps to it).
    fn show_slide(&mut self, source: SourceId, show: &Slideshow, index: usize) {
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

    /// One slide in the Inspector's list: its number, name, kind and time;
    /// the one shown is marked. For slides past the tiles.
    fn slide_row(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        index: usize,
        shown: bool,
    ) {
        let slide = &show.slides[index];
        let selected = self.selected_slide == Some((source, slide.id));
        let detail = format!("{} · {}", content_label(slide), time_label(show, slide));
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
                .interact(Sense::drag())
                .on_hover_text(t("slide-row-hint"));
            if self.scroll_to_slide == Some(slide.id) {
                response.scroll_to_me(Some(Align::Center));
                self.scroll_to_slide = None;
            }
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
            self.slide_clicks(&response, source, show, index, TilePlace::Inspector);
        });
    }

    /// A slide's right-click menu.
    fn slide_menu(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        show: &Slideshow,
        index: usize,
        place: TilePlace,
    ) {
        let slide = &show.slides[index];
        let id = Ref::from(source);
        match place {
            TilePlace::Inspector => {
                if ui.button(t("slide-edit")).clicked() {
                    self.open_slide_editor(source, slide.id);
                    ui.close();
                }
            }
            TilePlace::Editor => {
                if ui
                    .button(t("slide-show-now"))
                    .on_hover_text(t("slide-show-now-hint"))
                    .clicked()
                {
                    self.show_slide(source, show, index);
                    ui.close();
                }
            }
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
                self.scroll_to_slide = Some(copy);
                if place == TilePlace::Editor {
                    self.open_slide_editor(source, copy);
                }
            }
            ui.close();
        }
        ui.separator();
        if ui.button(t("slide-delete")).clicked() {
            // The slideshow editor moves on to the slide after it (or
            // before it, for the last), or closes with the last slide.
            let edited = matches!(
                self.editor_target(),
                Some(EditTarget::Slide(s, e)) if s == source && e == slide.id
            );
            let neighbour = show
                .slides
                .get(index + 1)
                .or_else(|| index.checked_sub(1).and_then(|i| show.slides.get(i)))
                .map(|s| s.id);
            self.run(Command::SlideshowSlideRemove {
                source: id,
                slide: slide.id,
            });
            if self.selected_slide == Some((source, slide.id)) {
                self.selected_slide = None;
            }
            if edited {
                match neighbour {
                    Some(next) => self.open_slide_editor(source, next),
                    None => self.canvas_editor = None,
                }
            }
            ui.close();
        }
    }

    /// The + of the slides: an empty slide, or a slide per image of a
    /// folder (which the slideshow then follows) or of picked images; at
    /// `at`, else at the end. The new slide is selected and brought into
    /// view; in the slideshow editor it is the one edited.
    fn add_slide_menu(
        &mut self,
        ui: &mut egui::Ui,
        source: SourceId,
        at: Option<usize>,
        place: TilePlace,
    ) {
        let content = if ui.button(t("slide-add-empty")).clicked() {
            Some(None)
        } else if ui
            .button(t("slide-add-folder"))
            .on_hover_text(t("slide-add-folder-hint"))
            .clicked()
        {
            ui.close();
            rfd::FileDialog::new()
                .pick_folder()
                .map(|folder| Some(SlideContent::Folder { folder }))
        } else if ui
            .button(t("slide-add-images"))
            .on_hover_text(t("slide-add-images-hint"))
            .clicked()
        {
            ui.close();
            pick_images().map(|files| Some(SlideContent::Images { files }))
        } else {
            None
        };
        let Some(content) = content else {
            return;
        };
        ui.close();
        self.add_slide(source, content, at, place);
    }

    /// Adds a slide (see [`Self::add_slide_menu`]). The Inspector stays as
    /// it is (slideshow feedback: it closed when the slide editor opened).
    fn add_slide(
        &mut self,
        source: SourceId,
        content: Option<SlideContent>,
        at: Option<usize>,
        place: TilePlace,
    ) {
        let reply = self.run(Command::SlideshowSlideAdd {
            source: Ref::from(source),
            content,
            at,
        });
        // A folder's slides come once it is listed: nothing to select yet.
        let snap = self.engine.snapshot();
        let made = reply
            .and_then(|r| r.created)
            .and_then(|c| c.parse::<SlideId>().ok())
            .filter(|id| {
                matches!(
                    snap.project.sources.get(&source).map(|s| &s.kind),
                    Some(SourceKind::Slideshow(show)) if show.slide(*id).is_some()
                )
            });
        if let Some(slide) = made {
            self.selected_slide = Some((source, slide));
            self.scroll_to_slide = Some(slide);
            if place == TilePlace::Editor {
                self.open_slide_editor(source, slide);
            }
        }
    }

    /// The selected slide's own settings (FB-56): how long it shows and
    /// how it comes in, each a pill with Default first.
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
        let title = tf("slide-settings", &[("n", &(index + 1))]);
        let width = kit::controls_width(ui.available_width());
        let id = |what: &str| egui::Id::unique(("slide", slide.id, what));
        let mut time = None;
        let mut transition: Option<Option<TransitionSpec>> = None;
        kit::section(ui, "slide-settings", &title, true, |ui| {
            kit::row(ui, None, t("slide-time"), |ui| {
                let current = match slide.time {
                    SlideTime::Show => TimeChoice::Default,
                    SlideTime::UntilVideoEnds => TimeChoice::Video,
                    SlideTime::Ms(_) => TimeChoice::Custom,
                };
                let options = [
                    (TimeChoice::Default, kit::Seg::Text(t("slide-default"))),
                    (TimeChoice::Video, kit::Seg::Text(t("slide-time-video"))),
                    (TimeChoice::Custom, kit::Seg::Text(t("slide-custom"))),
                ];
                let picked = kit::segmented(ui, Some(current), &options, Some(width));
                time = picked.map(|choice| match choice {
                    TimeChoice::Default => SlideTime::Show,
                    TimeChoice::Video => SlideTime::UntilVideoEnds,
                    TimeChoice::Custom => SlideTime::Ms(show.interval_ms),
                });
            });
            if let SlideTime::Ms(ms) = slide.time {
                kit::row(ui, None, "", |ui| {
                    let num = seconds_num(f64::from(MIN_SLIDE_MS) / 1000.0, 3600.0);
                    if let Some(v) = kit::number(ui, id("time"), f64::from(ms) / 1000.0, &num, 70.0)
                    {
                        time = Some(SlideTime::Ms((v * 1000.0).round() as u32));
                    }
                });
            }
            kit::row(ui, None, t("slideshow-transition"), |ui| {
                let current = slide.transition.map(|tr| tr.kind);
                if let Some(picked) = transition_pill(ui, current, true, width) {
                    transition = Some(picked.map(|kind| TransitionSpec {
                        kind,
                        ..show.transition_of(slide)
                    }));
                }
            });
            if let Some(mut own) = slide.transition
                && transition_details(ui, id("transition"), &mut own)
            {
                transition = Some(Some(own));
            }
            if let Some(warning) = self.slide_warning(show, slide) {
                ui.label(RichText::new(warning).small().color(palette::WARN));
            }
        });
        if time.is_some() || transition.is_some() {
            self.run(Command::SlideshowSlideUpdate {
                source: Ref::from(source),
                slide: slide.id,
                name: None,
                time,
                transition: transition.flatten(),
                show_transition: matches!(transition, Some(None)),
                content: None,
            });
        }
    }

    // ── The slideshow editor ──────────────────────────────────────────

    /// The slideshow editor (slideshow feedback): a header, the edited
    /// slide's layers over the slideshow's slides on the left, and the
    /// canvas at the slideshow's size.
    pub(super) fn slide_editor_panel(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        source: SourceId,
        slide: SlideId,
    ) {
        let project = &snap.project;
        let Some((element, show)) = project.sources.get(&source).and_then(|s| match &s.kind {
            SourceKind::Slideshow(show) => Some((s, show)),
            _ => None,
        }) else {
            self.canvas_editor = None;
            return;
        };
        let Some(index) = show.slides.iter().position(|s| s.id == slide) else {
            // The slide went (an undo, or its image left a followed
            // folder): on to the first, or closed without slides.
            match show.slides.first() {
                Some(first) => self.open_slide_editor(source, first.id),
                None => self.canvas_editor = None,
            }
            return;
        };
        let current = &show.slides[index];
        let now = clock::now_ms();
        let live = on_air(project, &snap.live, source)
            && phos_core::live::slides_on_air(show, source, &snap.live, now)
                .iter()
                .any(|(i, _)| *i == index);
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("edit-slideshow-title")).font(fonts::semibold(15.0)));
            // FB-56/57: slides have numbers, not names; no size here.
            ui.label(
                RichText::new(format!(
                    "{} · {}",
                    element.name,
                    tf(
                        "slideshow-slide",
                        &[("n", &(index + 1)), ("count", &show.slides.len())],
                    ),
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
        // FB-57: no help line under the canvas.
        let mut area = ui.available_rect_before_wrap();
        // The left column: the slide's layers, then the slides.
        let column = egui::Rect::from_min_size(area.min, vec2(EDITOR_COLUMN, area.height()));
        area.min.x = column.max.x + 8.0;
        let layers_height = (column.height() * 0.4)
            .max(140.0)
            .min(column.height() * 0.6);
        let layers = egui::Rect::from_min_size(column.min, vec2(column.width(), layers_height));
        let slides =
            egui::Rect::from_min_max(egui::pos2(column.min.x, layers.max.y + 8.0), column.max);
        ui.scope_builder(egui::UiBuilder::new().max_rect(layers), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("slide-layers")
                .auto_shrink([false, false])
                .show(ui, |ui| self.slide_layers(ui, snap, source, slide, items));
        });
        ui.scope_builder(egui::UiBuilder::new().max_rect(slides), |ui| {
            self.editor_slide_list(ui, snap, source, show);
        });
        let target = EditTarget::Slide(source, slide);
        let texture = self
            .editor_canvas
            .filter(|(t, _)| *t == target)
            .map(|(_, texture)| texture);
        let canvas = [show.size.width, show.size.height];
        // The other picked layers move with the selected one (FB-62).
        let others: Vec<ItemId> = self
            .picks
            .layers_in(target)
            .iter()
            .copied()
            .filter(|id| Some(*id) != selected)
            .collect();
        self.file_drop_zone(ui, area, drop::DropTarget::Slide(source, slide));
        let actions = match &mut self.canvas_editor {
            Some(editor) => editor.show(ui, area, canvas, items, texture, selected, &others),
            None => Vec::new(),
        };
        let mut updates = Vec::new();
        for action in actions {
            match action {
                // The Inspector shows the layer, or else the slideshow.
                EditorAction::Select(item) => {
                    self.selected_item = item;
                    self.selected_source = Some(source);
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
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let dragging = self
            .canvas_editor
            .as_ref()
            .is_some_and(CanvasEditor::dragging);
        if close || (escape && !dragging && !ui.ctx().egui_wants_keyboard_input()) {
            self.close_slide_editor();
        }
    }

    /// The slideshow editor's slides: a column of tiles with a + (a click
    /// edits a slide, a drag reorders), the edited one with a blue edge.
    fn editor_slide_list(
        &mut self,
        ui: &mut egui::Ui,
        snap: &Snapshot,
        source: SourceId,
        show: &Slideshow,
    ) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(
                    tf("slideshow-slides", &[("count", &show.slides.len())]).to_uppercase(),
                )
                .small()
                .color(palette::TEXT_DIM),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(RichText::new("+").strong(), |ui| {
                    // After the edited slide.
                    let at = match self.editor_target() {
                        Some(EditTarget::Slide(_, slide)) => show
                            .slides
                            .iter()
                            .position(|s| s.id == slide)
                            .map(|i| i + 1),
                        _ => None,
                    };
                    self.add_slide_menu(ui, source, at, TilePlace::Editor);
                })
                .response
                .on_hover_text(t("slide-add-hint"));
            });
        });
        // The tiles are drawn by the render thread for this slideshow.
        self.tiles_shown = Some(source);
        let textures = self.tile_textures(source);
        let steps = show.timeline(snap.live.slide_facts.get(&source));
        let pos = snap.live.slideshow(source).at(clock::now_ms(), &steps);
        let shown = slide_index(pos.current, steps.len()).map(|i| steps[i].slide);
        egui::ScrollArea::vertical()
            .id_salt("slide-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let width = ui.available_width().max(60.0);
                let aspect = show.size.height.max(1) as f32 / show.size.width.max(1) as f32;
                let picture = (width * aspect).clamp(20.0, width * 2.0);
                for index in 0..show.slides.len() {
                    let tile = SlideTile {
                        index,
                        shown: shown == Some(index),
                        texture: textures.get(&show.slides[index].id).copied(),
                        size: vec2(width, picture),
                    };
                    self.slide_tile(ui, source, show, &tile, TilePlace::Editor);
                    ui.add_space(4.0);
                }
            });
    }

    /// A slide's layers, top of the stack first, with a + to add one;
    /// library elements dropped here are placed on the slide.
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
                let of = EditTarget::Slide(source, slide);
                self.slide_layer_row(ui, project, of, item, index, items);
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

    /// One layer of a slide: its name, eye and lock; a drag restacks it.
    /// Shift and ⌘ pick several, as in a scene (FB-62).
    fn slide_layer_row(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        of: EditTarget,
        item: &SceneItem,
        index: usize,
        items: &[SceneItem],
    ) {
        let name = item_name(project, item);
        let picked = self.picks.layers_in(of).contains(&item.id);
        // On a picked layer the eye and the lock are for all of them.
        let targets: Vec<ItemId> = if picked {
            self.picks.layers_in(of).to_vec()
        } else {
            vec![item.id]
        };
        ui.horizontal(|ui| {
            let name_width = (ui.available_width() - LAYER_ICONS).max(24.0);
            let mut text = RichText::new(&name);
            if !item.visible {
                text = text.color(palette::TEXT_DIM);
            }
            // FB-66: a problem with the element, as on its tile in Elements.
            let warning = project
                .sources
                .get(&item.source)
                .and_then(|s| self.element_warning(s));
            let hover = match &warning {
                Some(warning) => format!("{name}\n{warning}"),
                None => name.clone(),
            };
            let response = ui
                .allocate_ui_with_layout(
                    vec2(name_width, ui.spacing().interact_size.y),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        if warning.is_some() {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            crate::kit::icon(ui, crate::symbols::Sym::Warning, 11.0, palette::WARN)
                                .on_hover_text(&hover);
                        }
                        ui.add(
                            egui::Button::selectable(
                                self.selected_item == Some(item.id) || picked,
                                text,
                            )
                            .truncate(),
                        )
                    },
                )
                .inner
                .interact(Sense::drag())
                .on_hover_text(hover);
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
                let commands = targets
                    .into_iter()
                    .map(|id| {
                        item_update(id, |u| {
                            if let Command::ItemUpdate {
                                visible: v,
                                locked: l,
                                ..
                            } = u
                            {
                                *v = visible;
                                *l = locked;
                            }
                        })
                    })
                    .collect();
                self.run_batch(commands);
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
                let order: Vec<ItemId> = items.iter().map(|i| i.id).collect();
                let modifiers = ui.input(|i| i.modifiers);
                self.picks.click_layer(of, item.id, &order, modifiers);
                self.selected_item = if self.picks.layers.contains(item.id) {
                    Some(item.id)
                } else {
                    self.picks.layers.ids.last().copied()
                };
            }
            if picked {
                response.context_menu(|ui| self.layers_menu(ui, items));
                return;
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
                if ui
                    .add(egui::Button::new(t("copy-layer")).shortcut_text("⌘C"))
                    .clicked()
                {
                    self.copy_layers(ui.ctx(), project, vec![item.id]);
                    ui.close();
                }
                if self.copied.is_some() {
                    let snap = self.engine().snapshot();
                    self.paste_buttons(ui, &snap, of);
                }
                ui.separator();
                self.layer_format_menu(ui, project, item.id);
                self.arrange_menu(ui, project, &[item.id]);
                self.reset_original_button(ui, project, item);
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

/// A slide's Duration pill (FB-56).
#[derive(Clone, Copy, PartialEq, Eq)]
enum TimeChoice {
    Default,
    Video,
    Custom,
}

/// Seconds with one decimal, between `min` and `max`.
fn seconds_num(min: f64, max: f64) -> Num {
    Num::whole(min, max).decimals(1).step(0.5).suffix(" s")
}

/// The Cut · Fade · Dip pill (FB-56), with Default first when `default`
/// (a slide's). Returns the pick: `Some(None)` is Default.
fn transition_pill(
    ui: &mut egui::Ui,
    current: Option<TransitionKind>,
    default: bool,
    width: f32,
) -> Option<Option<TransitionKind>> {
    let mut options: Vec<(Option<TransitionKind>, kit::Seg<'_>)> = Vec::new();
    if default {
        options.push((None, kit::Seg::Text(t("slide-default"))));
    }
    options.extend([
        (
            Some(TransitionKind::Cut),
            kit::Seg::Text(t("transition-cut")),
        ),
        (
            Some(TransitionKind::Fade),
            kit::Seg::Text(t("transition-fade")),
        ),
        (
            Some(TransitionKind::Dip),
            kit::Seg::Text(t("transition-dip")),
        ),
    ]);
    kit::segmented(ui, Some(current), &options, Some(width))
}

/// A transition's Duration row and, for a dip, its Colour row (FB-56).
fn transition_details(ui: &mut egui::Ui, id: egui::Id, spec: &mut TransitionSpec) -> bool {
    let mut changed = false;
    if spec.kind != TransitionKind::Cut {
        kit::row(ui, None, t("transition-duration"), |ui| {
            let num = Num::whole(0.05, 10.0).decimals(2).step(0.1).suffix(" s");
            if let Some(v) = kit::number(
                ui,
                id.with("duration"),
                f64::from(spec.duration_ms) / 1000.0,
                &num,
                70.0,
            ) {
                spec.duration_ms = (v * 1000.0).round() as u32;
                changed = true;
            }
        });
    }
    if spec.kind == TransitionKind::Dip {
        kit::row(ui, None, t("colour"), |ui| {
            let mut color = super::to_color32(spec.color);
            if ui.color_edit_button_srgba(&mut color).changed() {
                let [r, g, b, _] = color.to_srgba_unmultiplied();
                spec.color = phos_core::props::Rgba { r, g, b, a: 255 };
                changed = true;
            }
        });
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// Slideshow feedback: adding an empty slide in the Inspector of a
    /// slideshow layer kept the Inspector open on the new slide; in the
    /// slideshow editor it is the slide edited, and Edit Slideshow from a
    /// layer keeps the Inspector open too.
    #[test]
    fn adding_a_slide_keeps_the_inspector_open() {
        let engine =
            phos_core::Engine::start(Project::default(), None, phos_core::EngineConfig::default());
        let h = engine.handle();
        let mut workspace = Workspace::new(
            h.clone(),
            super::super::WorkspacePrefs::default(),
            None,
            None,
        );
        let run = |json: &str| {
            let command: Command = serde_json::from_str(json).unwrap();
            h.execute(command, phos_core::Origin::Ui)
                .unwrap()
                .created
                .unwrap_or_default()
        };
        run(r#"{"type":"screen.create","name":"Wall","width":1920,"height":1080}"#);
        run(r#"{"type":"scene.create","name":"A"}"#);
        let source: SourceId =
            run(r#"{"type":"source.create","name":"Show","kind":{"type":"slideshow"}}"#)
                .parse()
                .unwrap();
        let layer: ItemId =
            run(r#"{"type":"item.add","screen":"Wall","scene":"A","source":"Show"}"#)
                .parse()
                .unwrap();
        workspace.selected_item = Some(layer);
        let shown = |w: &Workspace| w.inspector_visible(&w.engine.snapshot());
        assert!(shown(&workspace));

        workspace.add_slide(source, None, None, TilePlace::Inspector);
        let slides = |w: &Workspace| match &w.engine.snapshot().project.sources[&source].kind {
            SourceKind::Slideshow(show) => show.slides.iter().map(|s| s.id).collect::<Vec<_>>(),
            _ => Vec::new(),
        };
        let first = slides(&workspace)[0];
        assert!(shown(&workspace), "the Inspector stays open");
        assert_eq!(
            workspace.selected_slide,
            Some((source, first)),
            "on the new slide"
        );
        assert!(workspace.canvas_editor.is_none(), "no editor jumped open");

        // Edit Slideshow from the layer: the editor on the selected slide,
        // and the Inspector shows the slideshow.
        workspace.selected_item = Some(layer);
        workspace.selected_source = None;
        workspace.edit_slideshow(source);
        assert_eq!(
            workspace.editor_target(),
            Some(EditTarget::Slide(source, first))
        );
        assert!(shown(&workspace));
        // + in the editor: the new slide comes after the edited one and is
        // the one edited.
        workspace.add_slide(source, None, Some(1), TilePlace::Editor);
        let second = slides(&workspace)[1];
        assert_eq!(
            workspace.editor_target(),
            Some(EditTarget::Slide(source, second))
        );
        assert_eq!(workspace.slide_tiles_target(), None, "no tiles drawn yet");
    }

    #[test]
    fn slides_are_named_by_their_content() {
        let designed = Slide::new(SlideContent::Designed { items: Vec::new() });
        assert_eq!(slide_name(&designed, 2), "Slide 3");
        assert_eq!(content_label(&designed), "0 layers");
        let image = |followed| Slide {
            image: Some(phos_core::slideshow::SlideImage {
                file: PathBuf::from("/media/Announcements/welcome.png"),
                followed,
            }),
            ..designed.clone()
        };
        assert_eq!(slide_name(&image(false), 0), "welcome");
        assert_eq!(content_label(&image(false)), "Image · welcome.png");
        assert_eq!(
            content_label(&image(true)),
            "From folder Announcements · welcome.png"
        );
        let named = Slide {
            name: Some("Coffee".into()),
            ..designed
        };
        assert_eq!(slide_name(&named, 0), "Coffee");
        let show = Slideshow::new(vec![named.clone()]);
        assert_eq!(time_label(&show, &named), "5 s");
    }
}
