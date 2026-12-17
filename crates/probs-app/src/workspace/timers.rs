//! The Timers & Messages dock tab (M3-06): run the timers (start, stop,
//! reset, a minute more or less, preset durations), add and edit them, and
//! show stage messages: typed for the moment or saved, one on air at a time.
//! Every button sends a [`Command`], so Companion can do the same.

use std::time::Duration;

use egui::{Align, Layout, RichText};
use probs_core::command::Ref;
use probs_core::ids::{MessageId, TimerId};
use probs_core::model::{Project, TimerDef, TimerKind};
use probs_core::timers::{self, MessageContent, TimeFormat};
use probs_core::{Command, Snapshot, clock};

use super::Workspace;
use crate::fonts;
use crate::i18n::{t, tf};
use crate::kit::{self, IconLook};
use crate::symbols::Sym;
use crate::theme::palette;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum KindChoice {
    Countdown,
    CountdownTo,
    Stopwatch,
}

impl KindChoice {
    const ALL: [Self; 3] = [Self::Countdown, Self::CountdownTo, Self::Stopwatch];

    fn of(kind: &TimerKind) -> Self {
        match kind {
            TimerKind::Countdown { .. } => Self::Countdown,
            TimerKind::CountdownTo { .. } => Self::CountdownTo,
            TimerKind::Stopwatch => Self::Stopwatch,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Countdown => t("timer-kind-countdown"),
            Self::CountdownTo => t("timer-kind-countdown-to"),
            Self::Stopwatch => t("timer-kind-stopwatch"),
        }
    }

    /// A timer of this kind, keeping what `old` had where it can.
    fn kind(self, old: &TimerKind) -> TimerKind {
        match (self, old) {
            (Self::Countdown, TimerKind::Countdown { seconds }) => {
                TimerKind::Countdown { seconds: *seconds }
            }
            (Self::Countdown, _) => TimerKind::Countdown { seconds: 300 },
            (Self::CountdownTo, TimerKind::CountdownTo { time }) => {
                TimerKind::CountdownTo { time: time.clone() }
            }
            (Self::CountdownTo, _) => TimerKind::CountdownTo {
                time: next_half_hour(),
            },
            (Self::Stopwatch, _) => TimerKind::Stopwatch,
        }
    }
}

/// A timer card's width and height in the Timers tab (FB-55).
const CARD_WIDTH: f32 = 270.0;
const CARD_HEIGHT: f32 = 78.0;

/// "5", "5:00" or "1:05:00" as seconds (minutes when there is no colon).
pub(super) fn parse_duration(text: &str) -> Option<u32> {
    let parts: Vec<&str> = text.trim().split(':').collect();
    let numbers: Option<Vec<u32>> = parts.iter().map(|p| p.trim().parse().ok()).collect();
    let seconds = match numbers?.as_slice() {
        [m] => m.checked_mul(60)?,
        [m, s] if *s < 60 => m.checked_mul(60)?.checked_add(*s)?,
        [h, m, s] if *m < 60 && *s < 60 => h.checked_mul(3600)?.checked_add(m * 60 + s)?,
        _ => return None,
    };
    (seconds > 0 && i64::from(seconds) <= timers::MAX_SECONDS).then_some(seconds)
}

/// The next full or half hour, "HH:MM".
fn next_half_hour() -> String {
    let minutes = (clock::wall_ms() / 60_000 / 30 + 1) * 30 % (24 * 60);
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// A name not used by another timer: "Countdown", "Countdown 2", …
fn free_name(project: &Project, base: &str) -> String {
    let used = |name: &str| {
        project
            .timers
            .values()
            .any(|t| t.name.eq_ignore_ascii_case(name))
    };
    if !used(base) {
        return base.to_owned();
    }
    (2..)
        .map(|n| format!("{base} {n}"))
        .find(|name| !used(name))
        .unwrap_or_else(|| base.to_owned())
}

impl Workspace {
    /// The Timers tab (FB-55): a grid of cards, one per timer, each with
    /// its controls; a click elsewhere on a card opens it in the Inspector.
    pub(super) fn timers_tab(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.menu_button(t("timer-new"), |ui| {
                    for choice in KindChoice::ALL {
                        if ui.button(choice.label()).clicked() {
                            ui.close();
                            self.create_timer(snap, choice);
                        }
                    }
                });
            });
        });
        ui.add_space(2.0);
        if snap.project.timers.is_empty() {
            ui.label(
                RichText::new(t("timers-empty"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
        }
        let now = clock::now_ms();
        let wall = clock::wall_ms();
        let mut next_repaint: Option<u64> = None;
        let list = super::timers_by_name(&snap.project);
        egui::ScrollArea::vertical()
            .id_salt("timers-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let gap = ui.spacing().item_spacing.x;
                let per_row = ((ui.available_width() + gap) / (CARD_WIDTH + gap))
                    .floor()
                    .max(1.0) as usize;
                for row in list.chunks(per_row) {
                    ui.horizontal_top(|ui| {
                        for timer in row {
                            let reading =
                                timers::read(timer, &snap.live.timer(timer.id), now, wall);
                            if let Some(wait) = reading.next_change_in_ms() {
                                next_repaint = Some(next_repaint.map_or(wait, |n| n.min(wait)));
                            }
                            self.timer_card(ui, timer, &reading);
                        }
                    });
                }
            });
        if let Some(wait) = next_repaint {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(wait.clamp(20, 1000)));
        }
    }

    /// One timer's card: its time, name, length or target time (editable),
    /// and its buttons.
    fn timer_card(&mut self, ui: &mut egui::Ui, timer: &TimerDef, reading: &timers::Reading) {
        // The card's own click is registered first, so the buttons and the
        // field on it are on top and take their clicks themselves.
        let (rect, card) =
            ui.allocate_exact_size(egui::vec2(CARD_WIDTH, CARD_HEIGHT), egui::Sense::click());
        let selected = self.selected_timer == Some(timer.id);
        let fill = if selected {
            palette::accent_bg()
        } else if card.hovered() {
            palette::BG_HOVER
        } else {
            palette::BG_RAISED
        };
        ui.painter().rect(
            rect,
            6.0,
            fill,
            egui::Stroke::new(1.0, palette::BORDER),
            egui::StrokeKind::Inside,
        );
        let inner = rect.shrink2(egui::vec2(10.0, 8.0));
        // A child, not a scope: the card's room is already taken.
        let ui = &mut ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(Layout::top_down(Align::Min)),
        );
        {
            ui.horizontal_top(|ui| {
                let colour = if reading.ended {
                    palette::LIVE_TEXT
                } else if reading.running {
                    palette::TEXT
                } else {
                    palette::TEXT_DIM
                };
                ui.add_sized(
                    [112.0, 28.0],
                    egui::Label::new(
                        RichText::new(TimeFormat::Auto.duration(reading.seconds()))
                            .font(fonts::mono(21.0))
                            .color(colour),
                    )
                    .selectable(false),
                );
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add(
                        egui::Label::new(RichText::new(&timer.name).strong())
                            .truncate()
                            .selectable(false),
                    );
                    self.timer_target(ui, timer, "card");
                });
            });
            ui.add_space(2.0);
            self.timer_buttons(ui, timer, reading);
        }
        if card.clicked() {
            self.selected_timer = Some(timer.id);
            self.selected_item = None;
            self.selected_source = None;
            self.picks.elements.clear();
            self.picks.layers.clear();
        }
        card.on_hover_text(t("timer-card-hint")).context_menu(|ui| {
            if ui.button(t("delete")).clicked() {
                ui.close();
                self.run(Command::TimerDelete {
                    timer: Ref::from(timer.id),
                });
            }
        });
    }

    /// Under a timer's name: its length or the time it counts to, editable
    /// on the card (FB-55), or that it is a stopwatch.
    /// `place` keeps the card's field and the Inspector's apart.
    fn timer_target(&mut self, ui: &mut egui::Ui, timer: &TimerDef, place: &'static str) {
        let id = Ref::from(timer.id);
        match &timer.kind {
            TimerKind::Countdown { seconds } => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    // The Inspector's row says "Length" already.
                    if place == "card" {
                        ui.label(
                            RichText::new(t("timer-duration"))
                                .small()
                                .color(palette::TEXT_DIM),
                        );
                    }
                    let current = TimeFormat::Auto.duration(i64::from(*seconds));
                    if let Some(text) = commit_field(
                        ui,
                        egui::Id::unique(("timer-length", place, timer.id)),
                        &current,
                        t("timer-length-hint"),
                    ) && let Some(seconds) = parse_duration(&text)
                    {
                        self.run(Command::TimerUpdate {
                            timer: id,
                            name: None,
                            kind: Some(TimerKind::Countdown { seconds }),
                            overrun: None,
                        });
                    }
                });
            }
            TimerKind::CountdownTo { time } => {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(
                        RichText::new(t("timer-until"))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                    if let Some(text) = commit_field(
                        ui,
                        egui::Id::unique(("timer-time", place, timer.id)),
                        time,
                        t("timer-time-hint"),
                    ) && timers::parse_time_of_day(&text).is_some()
                    {
                        self.run(Command::TimerUpdate {
                            timer: id,
                            name: None,
                            kind: Some(TimerKind::CountdownTo {
                                time: text.trim().to_owned(),
                            }),
                            overrun: None,
                        });
                    }
                });
            }
            TimerKind::Stopwatch => {
                ui.label(
                    RichText::new(t("timer-kind-stopwatch"))
                        .small()
                        .color(palette::TEXT_DIM),
                );
            }
        }
    }

    fn timer_buttons(&mut self, ui: &mut egui::Ui, timer: &TimerDef, reading: &timers::Reading) {
        // A countdown to a time runs by itself: no buttons.
        if matches!(timer.kind, TimerKind::CountdownTo { .. }) {
            return;
        }
        let id = Ref::from(timer.id);
        // FB-53: icons, with their words as tooltips.
        let look = IconLook {
            filled: true,
            size: egui::vec2(28.0, 22.0),
            ..IconLook::default()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let (sym, label, command) = if reading.running {
                (
                    Sym::Pause,
                    t("timer-stop"),
                    Command::TimerStop { timer: id.clone() },
                )
            } else {
                (
                    Sym::Play,
                    t("timer-start"),
                    Command::TimerStart { timer: id.clone() },
                )
            };
            if kit::icon_button_with(ui, sym, label, look).clicked() {
                self.run(command);
            }
            if kit::icon_button_with(ui, Sym::Reset, t("timer-reset"), look).clicked() {
                self.run(Command::TimerReset { timer: id.clone() });
            }
            for (sym, label, seconds) in [
                (Sym::Back60, t("timer-minus-minute"), -60),
                (Sym::Forward60, t("timer-plus-minute"), 60),
            ] {
                if kit::icon_button_with(ui, sym, label, look).clicked() {
                    self.run(Command::TimerAdjust {
                        timer: id.clone(),
                        seconds,
                    });
                }
            }
        });
    }

    /// The Inspector of a timer (FB-55): its name, kind, length or time,
    /// and whether it keeps counting past zero.
    pub(super) fn timer_inspector(&mut self, ui: &mut egui::Ui, timer: &TimerDef) {
        let id = Ref::from(timer.id);
        let width = ui.available_width();
        kit::section(ui, "timer-def", t("timer-section"), true, |ui| {
            kit::row(ui, None, t("timer-name"), |ui| {
                if let Some(name) = super::text_field_wide(
                    ui,
                    egui::Id::unique(("timer-name", timer.id)),
                    &timer.name,
                    false,
                    kit::controls_width(width),
                ) {
                    self.run(Command::TimerUpdate {
                        timer: id.clone(),
                        name: Some(name.trim().to_owned()),
                        kind: None,
                        overrun: None,
                    });
                }
            });
            kit::row(ui, None, t("timer-kind"), |ui| {
                let current = KindChoice::of(&timer.kind);
                let mut chosen = current;
                egui::ComboBox::from_id_salt(("timer-kind", timer.id))
                    .selected_text(current.label())
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for choice in KindChoice::ALL {
                            ui.selectable_value(&mut chosen, choice, choice.label());
                        }
                    });
                if chosen != current {
                    self.run(Command::TimerUpdate {
                        timer: id.clone(),
                        name: None,
                        kind: Some(chosen.kind(&timer.kind)),
                        overrun: None,
                    });
                }
            });
            match &timer.kind {
                TimerKind::Countdown { .. } => {
                    kit::row(ui, None, t("timer-duration"), |ui| {
                        self.timer_target(ui, timer, "inspector")
                    });
                }
                TimerKind::CountdownTo { time } => {
                    kit::row(ui, None, t("timer-time"), |ui| {
                        if let Some(text) = commit_field(
                            ui,
                            egui::Id::unique(("timer-time-inspector", timer.id)),
                            time,
                            t("timer-time-hint"),
                        ) && timers::parse_time_of_day(&text).is_some()
                        {
                            self.run(Command::TimerUpdate {
                                timer: id.clone(),
                                name: None,
                                kind: Some(TimerKind::CountdownTo {
                                    time: text.trim().to_owned(),
                                }),
                                overrun: None,
                            });
                        }
                    });
                }
                TimerKind::Stopwatch => {}
            }
            if !matches!(timer.kind, TimerKind::Stopwatch) {
                kit::row(ui, None, "", |ui| {
                    let mut overrun = timer.overrun;
                    if ui.checkbox(&mut overrun, t("timer-overrun")).changed() {
                        self.run(Command::TimerUpdate {
                            timer: id.clone(),
                            name: None,
                            kind: None,
                            overrun: Some(overrun),
                        });
                    }
                });
            }
        });
    }

    fn create_timer(&mut self, snap: &Snapshot, choice: KindChoice) {
        let (base, kind) = match choice {
            KindChoice::Countdown => (
                t("timer-kind-countdown"),
                TimerKind::Countdown { seconds: 300 },
            ),
            KindChoice::CountdownTo => (
                t("timer-kind-countdown-to"),
                TimerKind::CountdownTo {
                    time: next_half_hour(),
                },
            ),
            KindChoice::Stopwatch => (t("timer-kind-stopwatch"), TimerKind::Stopwatch),
        };
        let reply = self.run(Command::TimerCreate {
            name: free_name(&snap.project, base),
            kind,
            overrun: false,
        });
        // The new timer opens in the Inspector, to name it.
        let created: Option<TimerId> = reply.and_then(|r| r.created).and_then(|id| id.parse().ok());
        if let Some(id) = created {
            self.selected_timer = Some(id);
            self.selected_item = None;
            self.selected_source = None;
        }
    }

    /// The Messages tab (FB-55): what was the right half of Timers &
    /// Messages, now the whole width.
    pub(super) fn messages_tab(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        egui::ScrollArea::vertical()
            .id_salt("messages-list")
            .auto_shrink([false, false])
            .show(ui, |ui| self.message_list(ui, snap));
    }

    fn message_list(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        let shown = &snap.live.message.current;
        ui.label(RichText::new(t("messages")).strong());
        // The quick message: typed for the moment.
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.quick_message)
                    .hint_text(t("message-quick-hint"))
                    .desired_width(ui.available_width() - 150.0),
            )
            .on_hover_text(t("message-timer-hint"));
            let text = self.quick_message.trim().to_owned();
            if ui
                .add_enabled(!text.is_empty(), egui::Button::new(t("message-show")))
                .clicked()
            {
                self.run(Command::MessageShowText { text: text.clone() });
            }
            if ui
                .add_enabled(!text.is_empty(), egui::Button::new(t("message-save")))
                .on_hover_text(t("message-save-hint"))
                .clicked()
            {
                let name: String = text.chars().take(24).collect();
                if self
                    .run(Command::MessageCreate {
                        name,
                        text: text.clone(),
                    })
                    .is_some()
                {
                    self.quick_message.clear();
                }
            }
        });
        // What is on air, as the screens show it (with running timers).
        ui.horizontal(|ui| {
            let on_air = shown.as_ref().and_then(|c| c.text(&snap.project));
            match on_air {
                Some(text) => {
                    let (text, next) = timers::expand_timers(
                        text,
                        &snap.project,
                        &snap.live,
                        clock::now_ms(),
                        clock::wall_ms(),
                    );
                    if let Some(wait) = next {
                        ui.ctx()
                            .request_repaint_after(Duration::from_millis(wait.clamp(20, 1000)));
                    }
                    ui.label(
                        RichText::new(t("on-air"))
                            .small()
                            .strong()
                            .color(palette::LIVE_TEXT),
                    );
                    ui.label(RichText::new(text).italics());
                    if ui.button(t("message-hide")).clicked() {
                        self.run(Command::MessageHide);
                    }
                }
                None => {
                    ui.label(
                        RichText::new(t("message-none"))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                }
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(t("messages-saved"))
                    .small()
                    .color(palette::TEXT_DIM),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button(t("message-new")).clicked() {
                    let n = snap.project.messages.len() + 1;
                    self.run(Command::MessageCreate {
                        name: tf("message-default-name", &[("n", &n)]),
                        text: String::new(),
                    });
                }
            });
        });
        let mut messages: Vec<_> = snap.project.messages.values().collect();
        messages.sort_by(|a, b| super::by_name(&a.name, &b.name));
        for message in messages {
            let id: MessageId = message.id;
            let on_air = *shown == Some(MessageContent::Saved { message: id });
            ui.horizontal(|ui| {
                ui.label(RichText::new(&message.name).strong().color(if on_air {
                    palette::LIVE_TEXT
                } else {
                    palette::TEXT
                }));
                // FB-55: the tab is all messages now, so the text is wide.
                let width = (ui.available_width() - 130.0).max(150.0);
                if let Some(text) = super::text_field_wide(
                    ui,
                    egui::Id::unique(("message-text", id)),
                    &message.text,
                    false,
                    width,
                ) {
                    self.run(Command::MessageUpdate {
                        message: Ref::from(id),
                        name: None,
                        text: Some(text),
                    });
                }
                let (label, command) = if on_air {
                    (t("message-hide"), Command::MessageHide)
                } else {
                    (
                        t("message-show"),
                        Command::MessageShow {
                            message: Ref::from(id),
                        },
                    )
                };
                if ui.button(label).clicked() {
                    self.run(command);
                }
                let more = IconLook {
                    filled: true,
                    size: egui::vec2(28.0, crate::theme::CONTROL_HEIGHT),
                    ..IconLook::default()
                };
                kit::icon_menu(ui, Sym::More, t("more"), more, |ui| {
                    if ui.button(t("rename")).clicked() {
                        ui.close();
                        self.rename_message(id, &message.name);
                    }
                    if ui.button(t("delete")).clicked() {
                        ui.close();
                        self.run(Command::MessageDelete {
                            message: Ref::from(id),
                        });
                    }
                });
            });
        }
    }
}

/// A small field that sends its text only when it is done (Enter or a
/// click elsewhere) and changed: a half-typed length or time never goes
/// out. Shows `current` while it isn't being edited.
fn commit_field(ui: &mut egui::Ui, id: egui::Id, current: &str, hint: &str) -> Option<String> {
    let mut text = ui
        .data(|d| d.get_temp::<String>(id))
        .unwrap_or_else(|| current.to_owned());
    let focused = ui.memory(|m| m.has_focus(id));
    let response = ui
        .add(
            egui::TextEdit::singleline(&mut text)
                .id(id)
                .font(fonts::mono(12.0))
                .frame(kit::field_frame(focused))
                .desired_width(64.0),
        )
        .on_hover_text(hint);
    if response.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
        None
    } else {
        ui.data_mut(|d| d.remove::<String>(id));
        (response.lost_focus() && text.trim() != current.trim()).then_some(text)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_duration;

    #[test]
    fn durations_parse_as_minutes_or_clock_times() {
        assert_eq!(parse_duration("5"), Some(300));
        assert_eq!(parse_duration(" 4:30 "), Some(270));
        assert_eq!(parse_duration("1:05:00"), Some(3900));
        assert_eq!(parse_duration("0"), None);
        assert_eq!(parse_duration("1:75"), None);
        assert_eq!(parse_duration("abc"), None);
        assert_eq!(parse_duration("100:00:00"), None, "over 99 hours");
    }
}
