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

use super::{Workspace, text_field};
use crate::fonts;
use crate::i18n::{t, tf};
use crate::kit::{self, IconLook};
use crate::symbols::Sym;
use crate::theme::palette;

/// Countdown lengths offered by a timer's Presets menu, in minutes.
const PRESET_MINUTES: [u32; 10] = [1, 2, 3, 5, 10, 15, 20, 30, 45, 60];

/// A timer being edited in the dock.
#[derive(Clone, Debug)]
pub(super) struct TimerEdit {
    id: TimerId,
    name: String,
    kind: KindChoice,
    /// "5:00" for a countdown.
    duration: String,
    /// "10:30" for a countdown to a time.
    time: String,
    overrun: bool,
}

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
}

impl TimerEdit {
    fn of(timer: &TimerDef) -> Self {
        let (duration, time) = match &timer.kind {
            TimerKind::Countdown { seconds } => (
                TimeFormat::Auto.duration(i64::from(*seconds)),
                String::new(),
            ),
            TimerKind::CountdownTo { time } => ("5:00".to_owned(), time.clone()),
            TimerKind::Stopwatch => ("5:00".to_owned(), String::new()),
        };
        Self {
            id: timer.id,
            name: timer.name.clone(),
            kind: KindChoice::of(&timer.kind),
            duration,
            time: if time.is_empty() {
                next_half_hour()
            } else {
                time
            },
            overrun: timer.overrun,
        }
    }

    /// The timer kind the form describes, or why it cannot be saved.
    fn kind(&self) -> Result<TimerKind, &'static str> {
        match self.kind {
            KindChoice::Countdown => parse_duration(&self.duration)
                .map(|seconds| TimerKind::Countdown { seconds })
                .ok_or(t("timer-bad-duration")),
            KindChoice::CountdownTo => timers::parse_time_of_day(&self.time)
                .map(|_| TimerKind::CountdownTo {
                    time: self.time.trim().to_owned(),
                })
                .ok_or(t("timer-bad-time")),
            KindChoice::Stopwatch => Ok(TimerKind::Stopwatch),
        }
    }
}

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

/// A short description: "Countdown · 5:00", "Until 10:30", "Stopwatch".
fn summary(timer: &TimerDef) -> String {
    match &timer.kind {
        TimerKind::Countdown { seconds } => tf(
            "timer-summary-countdown",
            &[("length", &TimeFormat::Auto.duration(i64::from(*seconds)))],
        ),
        TimerKind::CountdownTo { time } => tf("timer-summary-until", &[("time", time)]),
        TimerKind::Stopwatch => t("timer-kind-stopwatch").to_owned(),
    }
}

impl Workspace {
    pub(super) fn timers_tab(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.columns(2, |columns| {
            egui::ScrollArea::vertical()
                .id_salt("timers-list")
                .show(&mut columns[0], |ui| self.timer_list(ui, snap));
            egui::ScrollArea::vertical()
                .id_salt("messages-list")
                .show(&mut columns[1], |ui| self.message_list(ui, snap));
        });
    }

    fn timer_list(&mut self, ui: &mut egui::Ui, snap: &Snapshot) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t("timers")).strong());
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
        for timer in super::timers_by_name(&snap.project) {
            let reading = timers::read(timer, &snap.live.timer(timer.id), now, wall);
            if let Some(wait) = reading.next_change_in_ms() {
                next_repaint = Some(next_repaint.map_or(wait, |n| n.min(wait)));
            }
            ui.separator();
            ui.horizontal(|ui| {
                let colour = if reading.ended {
                    palette::LIVE_TEXT
                } else if reading.running {
                    palette::TEXT
                } else {
                    palette::TEXT_DIM
                };
                ui.add_sized(
                    [96.0, 28.0],
                    egui::Label::new(
                        RichText::new(TimeFormat::Auto.duration(reading.seconds()))
                            .font(fonts::mono(22.0))
                            .color(colour),
                    ),
                );
                ui.vertical(|ui| {
                    ui.label(RichText::new(&timer.name).strong());
                    ui.label(
                        RichText::new(summary(timer))
                            .small()
                            .color(palette::TEXT_DIM),
                    );
                });
            });
            self.timer_buttons(ui, timer, &reading);
            if self
                .timer_edit
                .as_ref()
                .is_some_and(|edit| edit.id == timer.id)
            {
                self.timer_form(ui);
            }
        }
        if let Some(wait) = next_repaint {
            ui.ctx()
                .request_repaint_after(Duration::from_millis(wait.clamp(20, 1000)));
        }
    }

    fn timer_buttons(&mut self, ui: &mut egui::Ui, timer: &TimerDef, reading: &timers::Reading) {
        let id = Ref::from(timer.id);
        // FB-53: icons, with their words as tooltips.
        let look = IconLook {
            filled: true,
            size: egui::vec2(28.0, crate::theme::CONTROL_HEIGHT),
            ..IconLook::default()
        };
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if !matches!(timer.kind, TimerKind::CountdownTo { .. }) {
                let running = reading.running;
                let (sym, label, command) = if running {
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
            }
            if matches!(timer.kind, TimerKind::Countdown { .. }) {
                ui.menu_button(t("timer-presets"), |ui| {
                    for minutes in PRESET_MINUTES {
                        if ui
                            .button(tf("timer-preset", &[("minutes", &minutes)]))
                            .clicked()
                        {
                            ui.close();
                            self.run(Command::TimerUpdate {
                                timer: id.clone(),
                                name: None,
                                kind: Some(TimerKind::Countdown {
                                    seconds: minutes * 60,
                                }),
                                overrun: None,
                            });
                        }
                    }
                });
            }
            kit::icon_menu(ui, Sym::More, t("more"), look, |ui| {
                if ui.button(t("timer-edit")).clicked() {
                    ui.close();
                    self.timer_edit = Some(TimerEdit::of(timer));
                }
                if ui.button(t("delete")).clicked() {
                    ui.close();
                    self.run(Command::TimerDelete { timer: id.clone() });
                }
            });
        });
    }

    fn timer_form(&mut self, ui: &mut egui::Ui) {
        let Some(mut edit) = self.timer_edit.take() else {
            return;
        };
        let mut keep = true;
        egui::Frame::NONE
            .fill(palette::BG_RAISED)
            .corner_radius(egui::CornerRadius::same(6))
            .inner_margin(egui::Margin::same(8))
            .show(ui, |ui| {
                egui::Grid::new(("timer-form", edit.id))
                    .num_columns(2)
                    .show(ui, |ui| {
                        ui.label(RichText::new(t("timer-name")).color(palette::TEXT_DIM));
                        ui.text_edit_singleline(&mut edit.name);
                        ui.end_row();
                        ui.label(RichText::new(t("timer-kind")).color(palette::TEXT_DIM));
                        egui::ComboBox::from_id_salt(("timer-kind", edit.id))
                            .selected_text(edit.kind.label())
                            .show_ui(ui, |ui| {
                                for choice in KindChoice::ALL {
                                    ui.selectable_value(&mut edit.kind, choice, choice.label());
                                }
                            });
                        ui.end_row();
                        match edit.kind {
                            KindChoice::Countdown => {
                                ui.label(
                                    RichText::new(t("timer-duration")).color(palette::TEXT_DIM),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut edit.duration)
                                        .desired_width(80.0),
                                );
                                ui.end_row();
                            }
                            KindChoice::CountdownTo => {
                                ui.label(RichText::new(t("timer-time")).color(palette::TEXT_DIM));
                                ui.add(
                                    egui::TextEdit::singleline(&mut edit.time).desired_width(80.0),
                                );
                                ui.end_row();
                            }
                            KindChoice::Stopwatch => {}
                        }
                        if edit.kind != KindChoice::Stopwatch {
                            ui.label("");
                            ui.checkbox(&mut edit.overrun, t("timer-overrun"));
                            ui.end_row();
                        }
                    });
                let kind = edit.kind();
                if let Err(why) = kind {
                    ui.label(RichText::new(why).small().color(palette::WARN));
                }
                ui.horizontal(|ui| {
                    let save = ui.add_enabled(kind.is_ok(), egui::Button::new(t("save")));
                    if save.clicked()
                        && let Ok(kind) = kind
                    {
                        let done = self.run(Command::TimerUpdate {
                            timer: Ref::from(edit.id),
                            name: Some(edit.name.clone()),
                            kind: Some(kind),
                            overrun: Some(edit.overrun),
                        });
                        keep = done.is_none();
                    }
                    if ui.button(t("cancel")).clicked() {
                        keep = false;
                    }
                });
            });
        if keep {
            self.timer_edit = Some(edit);
        }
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
        let created: Option<TimerId> = reply.and_then(|r| r.created).and_then(|id| id.parse().ok());
        if let Some(id) = created
            && let Some(timer) = self.engine.snapshot().project.timers.get(&id)
        {
            self.timer_edit = Some(TimerEdit::of(timer));
        }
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
                if let Some(text) = text_field(
                    ui,
                    egui::Id::unique(("message-text", id)),
                    &message.text,
                    false,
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
