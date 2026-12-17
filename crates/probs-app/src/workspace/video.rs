//! Inspector → a video's or sound's controls (M2-06), with FB-29: the
//! timeline (scrub, the cut-in and cut-off points), how a video ends, and
//! the video countdown's video.

use std::time::Duration;

use egui::{Rect, RichText, Sense, Stroke, pos2, vec2};
use probs_core::command::{Command, Ref};
use probs_core::live::LiveState;
use probs_core::model::{Playback, Project, Source, SourceKind, VideoEnd};

use super::{PlayStatus, Workspace, clock_time};
use crate::i18n::{t, tf};
use crate::symbols::Sym;
use crate::theme::palette;

/// What a drag on the timeline moves.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Head,
    In,
    Out,
}

/// A handle drag in progress: what, and where it is now (file time).
#[derive(Clone, Copy, Debug)]
struct Dragging {
    grab: Grab,
    at_ms: u64,
}

impl Workspace {
    /// A video's or sound's timeline, Play/Pause, Restart and Loop; for a
    /// video, the trim points and its end.
    pub(super) fn video_controls(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        live: &LiveState,
        source: &Source,
    ) {
        let (looping, playback) = match &source.kind {
            SourceKind::Video {
                looping, playback, ..
            } => (*looping, Some(playback)),
            SourceKind::Audio { looping, .. } => (*looping, None),
            _ => return,
        };
        let id = Ref::from(source.id);
        // On a slide, from when its slide came up (FB-10).
        let state =
            probs_core::live::media_state(project, live, source.id, probs_core::clock::now_ms());
        let status = self.video_status.get(&source.id);
        if let Some(PlayStatus::Failed(why)) = status {
            ui.label(
                RichText::new(tf("video-failed", &[("reason", why)]))
                    .small()
                    .color(palette::WARN),
            );
        }
        let now = probs_core::clock::now_ms();
        if let Some(PlayStatus::Ready { duration_ms }) = status {
            let duration = *duration_ms;
            let trim = playback.cloned().unwrap_or_default();
            let head = probs_media::Playhead {
                media_ms: state.media_ms(now),
                looping,
                playing: state.playing,
                in_ms: trim.in_ms,
                out_ms: trim.out_ms,
                fade_out_ms: None,
            };
            let at = probs_media::video::file_time(head, duration);
            self.timeline(ui, source, duration, at, playback);
            let (start, _) = trim.span(duration);
            ui.label(
                RichText::new(format!(
                    "{} / {}",
                    clock_time(at - start),
                    clock_time(trim.length(duration))
                ))
                .monospace()
                .color(palette::TEXT_DIM),
            );
            if state.playing {
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
            if let Some(playback) = playback {
                self.trim_buttons(ui, source, playback, duration, at);
            }
        }
        // FB-53: icons, the words as tooltips.
        crate::kit::row(ui, None, t("video-playback"), |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let look = crate::kit::IconLook {
                filled: true,
                size: vec2(28.0, crate::theme::CONTROL_HEIGHT),
                ..crate::kit::IconLook::default()
            };
            let (sym, label, command) = if state.playing {
                (
                    Sym::Pause,
                    t("video-pause"),
                    Command::MediaPause { source: id.clone() },
                )
            } else {
                (
                    Sym::Play,
                    t("video-play"),
                    Command::MediaPlay { source: id.clone() },
                )
            };
            if crate::kit::icon_button_with(ui, sym, label, look).clicked() {
                self.run(command);
            }
            if crate::kit::icon_button_with(ui, Sym::Restart, t("video-restart"), look).clicked() {
                self.run(Command::MediaRestart { source: id.clone() });
            }
            let loop_look = crate::kit::IconLook {
                colour: looping.then(palette::accent),
                ..look
            };
            if crate::kit::icon_button_with(ui, Sym::Repeat, t("video-loop"), loop_look).clicked() {
                let mut kind = source.kind.clone();
                if let SourceKind::Video { looping, .. } | SourceKind::Audio { looping, .. } =
                    &mut kind
                {
                    *looping = !*looping;
                }
                self.set_kind(source, kind);
            }
        });
        if let Some(playback) = playback.filter(|_| !looping) {
            self.video_end(ui, source, playback);
        }
        ui.add_space(6.0);
    }

    /// The whole file as a bar: the part that plays, the cut-in and cut-off
    /// handles (a video's), and where it is. Drag the handles to trim (one
    /// change when let go), anywhere else to scrub.
    fn timeline(
        &mut self,
        ui: &mut egui::Ui,
        source: &Source,
        duration: u64,
        at: u64,
        playback: Option<&Playback>,
    ) {
        let (rect, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click_and_drag());
        let track = Rect::from_min_max(
            pos2(rect.left() + 6.0, rect.center().y - 4.0),
            pos2(rect.right() - 6.0, rect.center().y + 4.0),
        );
        let span = duration.max(1) as f32;
        let x_of = |ms: u64| track.left() + track.width() * (ms as f32 / span).clamp(0.0, 1.0);
        let ms_of = |x: f32| (((x - track.left()) / track.width()).clamp(0.0, 1.0) * span) as u64;
        let key = egui::Id::unique(("timeline", source.id));
        let mut dragging: Option<Dragging> = ui.data(|d| d.get_temp(key));
        let trim = playback.cloned().unwrap_or_default();
        let (mut start, mut end) = trim.span(duration);
        if let Some(pos) = response.interact_pointer_pos() {
            if dragging.is_none() {
                // Near a handle: move it; elsewhere: move the playhead.
                let near = |ms: u64| (x_of(ms) - pos.x).abs() <= 7.0;
                let grab = match playback {
                    Some(_) if near(end) && !near(start) => Grab::Out,
                    Some(_) if near(start) => Grab::In,
                    _ => Grab::Head,
                };
                dragging = Some(Dragging {
                    grab,
                    at_ms: ms_of(pos.x),
                });
            }
            if let Some(d) = &mut dragging {
                d.at_ms = ms_of(pos.x);
                match d.grab {
                    Grab::In => d.at_ms = d.at_ms.min(end.saturating_sub(100)),
                    Grab::Out => d.at_ms = d.at_ms.max(start + 100).min(duration),
                    Grab::Head => d.at_ms = d.at_ms.clamp(start, end),
                }
            }
        }
        if let Some(d) = dragging {
            match d.grab {
                Grab::In => start = d.at_ms,
                Grab::Out => end = d.at_ms,
                Grab::Head => {}
            }
            // Show the frame at the handle or the playhead as it moves.
            if response.dragged() || response.clicked() {
                self.run(Command::MediaSeek {
                    source: Ref::from(source.id),
                    position_ms: d.at_ms.saturating_sub(start.min(d.at_ms)),
                });
            }
        }
        let done = response.drag_stopped() || response.clicked();
        if done && let (Some(d), Some(playback)) = (dragging, playback) {
            let mut new = playback.clone();
            match d.grab {
                Grab::In => new.in_ms = d.at_ms,
                Grab::Out => new.out_ms = (d.at_ms < duration).then_some(d.at_ms),
                Grab::Head => {}
            }
            if new != *playback {
                self.set_playback(source, new);
            }
        }
        if done || response.interact_pointer_pos().is_none() {
            dragging = None;
        }
        ui.data_mut(|data| match dragging {
            Some(d) => {
                data.insert_temp(key, d);
            }
            None => data.remove::<Dragging>(key),
        });

        let painter = ui.painter_at(rect);
        painter.rect_filled(track, 3.0, palette::BG_HOVER);
        let kept = Rect::from_x_y_ranges(x_of(start)..=x_of(end), track.y_range());
        painter.rect_filled(kept, 3.0, palette::accent_border());
        if playback.is_some() {
            for ms in [start, end] {
                let x = x_of(ms);
                painter.rect_filled(
                    Rect::from_center_size(pos2(x, rect.center().y), vec2(4.0, 20.0)),
                    2.0,
                    palette::accent(),
                );
            }
        }
        let head = match dragging {
            Some(Dragging {
                grab: Grab::Head,
                at_ms,
            }) => at_ms,
            _ => at,
        };
        let x = x_of(head);
        painter.line_segment(
            [pos2(x, rect.top() + 2.0), pos2(x, rect.bottom() - 2.0)],
            Stroke::new(2.0, palette::TEXT),
        );
        response.on_hover_text(t("video-timeline-hint"));
    }

    /// Set In and Set Out at the playhead, and Clear when trimmed.
    fn trim_buttons(
        &mut self,
        ui: &mut egui::Ui,
        source: &Source,
        playback: &Playback,
        duration: u64,
        at: u64,
    ) {
        let (start, end) = playback.span(duration);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!("{} – {}", clock_time(start), clock_time(end)))
                    .small()
                    .color(palette::TEXT_DIM),
            );
            let mut new = playback.clone();
            if ui
                .small_button(t("video-set-in"))
                .on_hover_text(t("video-set-in-hint"))
                .clicked()
                && at + 100 < end
            {
                new.in_ms = at;
            }
            if ui
                .small_button(t("video-set-out"))
                .on_hover_text(t("video-set-out-hint"))
                .clicked()
                && at > start + 100
            {
                new.out_ms = (at < duration).then_some(at);
            }
            let trimmed = playback.in_ms > 0 || playback.out_ms.is_some();
            if trimmed
                && ui
                    .small_button("×")
                    .on_hover_text(t("video-trim-clear-hint"))
                    .clicked()
            {
                new.in_ms = 0;
                new.out_ms = None;
            }
            if new != *playback {
                self.set_playback(source, new);
            }
        });
    }

    /// End: hold the last frame, fade to clear or fade to black, and the
    /// fade's length.
    fn video_end(&mut self, ui: &mut egui::Ui, source: &Source, playback: &Playback) {
        let label = |end: VideoEnd| match end {
            VideoEnd::Hold => t("video-end-hold"),
            VideoEnd::FadeClear => t("video-end-fade-clear"),
            VideoEnd::FadeBlack => t("video-end-fade-black"),
        };
        let mut new = playback.clone();
        crate::kit::row(ui, None, t("video-end"), |ui| {
            egui::ComboBox::from_id_salt(("video-end", source.id))
                .selected_text(label(playback.end))
                .show_ui(ui, |ui| {
                    for end in [VideoEnd::Hold, VideoEnd::FadeClear, VideoEnd::FadeBlack] {
                        ui.selectable_value(&mut new.end, end, label(end));
                    }
                });
            if playback.end != VideoEnd::Hold {
                let seconds = playback.end_fade_ms as f64 / 1000.0;
                let num = crate::kit::Num::whole(0.0, 10.0)
                    .decimals(1)
                    .step(0.1)
                    .suffix(" s");
                let id = egui::Id::unique(("video-end-fade", source.id));
                if let Some(seconds) = crate::kit::number(ui, id, seconds, &num, 60.0) {
                    new.end_fade_ms = (seconds * 1000.0).round() as u64;
                }
            }
        });
        if new != *playback {
            self.set_playback(source, new);
        }
    }

    fn set_playback(&mut self, source: &Source, playback: Playback) {
        let mut kind = source.kind.clone();
        if let SourceKind::Video { playback: p, .. } = &mut kind {
            *p = playback;
        }
        self.set_kind(source, kind);
    }

    fn set_kind(&mut self, source: &Source, kind: SourceKind) {
        self.run(Command::SourceUpdate {
            source: Ref::from(source.id),
            name: None,
            kind: Some(kind),
        });
    }

    /// For a video countdown, which video it counts down (FB-29).
    pub(super) fn countdown_video(
        &mut self,
        ui: &mut egui::Ui,
        project: &Project,
        source: &Source,
    ) {
        let SourceKind::VideoCountdown { video } = &source.kind else {
            return;
        };
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("timer-shows")).color(palette::TEXT_DIM));
            let current = match video {
                None => t("countdown-any"),
                Some(video) => project
                    .sources
                    .get(video)
                    .map_or(t("countdown-video-missing"), |s| s.name.as_str()),
            };
            egui::ComboBox::from_id_salt(("countdown-of", source.id))
                .selected_text(current)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(video.is_none(), t("countdown-any"))
                        .on_hover_text(t("countdown-any-hint"))
                        .clicked()
                    {
                        self.set_kind(source, SourceKind::VideoCountdown { video: None });
                    }
                    for other in videos(project) {
                        if ui
                            .selectable_label(*video == Some(other.id), &other.name)
                            .clicked()
                        {
                            let kind = SourceKind::VideoCountdown {
                                video: Some(other.id),
                            };
                            self.set_kind(source, kind);
                        }
                    }
                });
        });
        ui.add_space(6.0);
    }
}

/// The project's video elements, by name.
pub(super) fn videos(project: &Project) -> Vec<&Source> {
    let mut videos: Vec<&Source> = project
        .sources
        .values()
        .filter(|s| matches!(s.kind, SourceKind::Video { .. }))
        .collect();
    videos.sort_by(|a, b| super::by_name(&a.name, &b.name));
    videos
}
