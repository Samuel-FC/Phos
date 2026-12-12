//! Timers, the clock and stage messages (M3-01, M3-03): how a timer reads at
//! a moment, how it is written on screen, and which message is shown.
//!
//! Like slideshows and media, a timer's state is anchored in time: at
//! `since_ms` it had counted `elapsed_ms`, and while it runs it counts on
//! from there. Nothing ticks; every reader computes the value for its own
//! moment, so all screens agree. Countdowns to a time of day follow the wall
//! clock instead, passed in as milliseconds since local midnight.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{MessageId, TimerId};
use crate::live::LiveState;
use crate::model::{Project, TimerDef, TimerKind};

/// Milliseconds in a day.
pub const DAY_MS: u64 = 24 * 3_600_000;
/// The longest countdown and the furthest a timer can be set: 99 hours.
pub const MAX_SECONDS: i64 = 99 * 3600;

/// A timer's running state. One without an entry stands at its start.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TimerLive {
    /// Time counted at `since_ms`: from the start of a countdown, or by a
    /// stopwatch. Negative when a countdown was set above its duration.
    pub elapsed_ms: i64,
    pub since_ms: u64,
    pub running: bool,
    /// A countdown reached zero (reported once, cleared when time is added).
    #[serde(default)]
    pub ended: bool,
}

impl TimerLive {
    /// Time counted at `now_ms`.
    pub fn elapsed_at(&self, now_ms: u64) -> i64 {
        if self.running {
            let run = i64::try_from(now_ms.saturating_sub(self.since_ms)).unwrap_or(i64::MAX);
            self.elapsed_ms.saturating_add(run)
        } else {
            self.elapsed_ms
        }
    }

    /// The same timer, re-anchored at `now_ms` with `elapsed_ms` counted.
    fn at(elapsed_ms: i64, now_ms: u64, running: bool) -> Self {
        Self {
            elapsed_ms,
            since_ms: now_ms,
            running,
            ended: false,
        }
    }
}

/// What a timer shows at one moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    /// Time left (countdowns, negative in overtime) or counted (stopwatch).
    pub ms: i64,
    pub counts_down: bool,
    pub running: bool,
    /// A countdown is at or past zero: shown in its overrun colour.
    pub ended: bool,
}

impl Reading {
    /// Whole seconds as shown: countdowns round up (5:00 until a full second
    /// has gone, 0:00 only at the end), stopwatches round down.
    pub fn seconds(&self) -> i64 {
        if self.counts_down {
            self.ms.div_euclid(1000) + i64::from(self.ms.rem_euclid(1000) != 0)
        } else {
            self.ms.div_euclid(1000)
        }
    }

    /// How long until the shown second changes (`None`: it does not by
    /// itself).
    pub fn next_change_in_ms(&self) -> Option<u64> {
        if !self.running {
            return None;
        }
        let into = self.ms.rem_euclid(1000);
        let wait = if self.counts_down {
            if into == 0 { 1000 } else { into }
        } else {
            1000 - into
        };
        u64::try_from(wait).ok()
    }
}

/// How `timer` reads at `now_ms` ([`crate::clock::now_ms`]), `wall_ms` being
/// the local time of day (for countdowns to a time).
pub fn read(timer: &TimerDef, live: &TimerLive, now_ms: u64, wall_ms: u64) -> Reading {
    let (ms, counts_down, running) = match &timer.kind {
        TimerKind::Countdown { seconds } => (
            i64::from(*seconds) * 1000 - live.elapsed_at(now_ms),
            true,
            live.running,
        ),
        TimerKind::CountdownTo { time } => {
            let target = parse_time_of_day(time).unwrap_or(0);
            let left = i64::try_from(target).unwrap_or(0) - i64::try_from(wall_ms).unwrap_or(0);
            (left, true, true)
        }
        TimerKind::Stopwatch => (live.elapsed_at(now_ms).max(0), false, live.running),
    };
    let ms = if counts_down && !timer.overrun {
        ms.max(0)
    } else {
        ms
    };
    // A stopped countdown at zero stays put; overtime keeps counting.
    let running = running && !(counts_down && !timer.overrun && ms == 0);
    Reading {
        ms,
        counts_down,
        running,
        ended: counts_down && ms <= 0,
    }
}

/// "HH:MM" or "HH:MM:SS" as milliseconds since midnight.
pub fn parse_time_of_day(text: &str) -> Option<u64> {
    let mut parts = text.trim().split(':');
    let mut next = |max: u64| {
        parts
            .next()
            .and_then(|p| p.trim().parse::<u64>().ok())
            .filter(|v| *v < max)
    };
    let hours = next(24)?;
    let minutes = next(60)?;
    let seconds = match parts.next() {
        Some(p) => p.trim().parse::<u64>().ok().filter(|v| *v < 60)?,
        None => 0,
    };
    parts
        .next()
        .is_none()
        .then_some(((hours * 60 + minutes) * 60 + seconds) * 1000)
}

/// How a timer is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimerFormat {
    /// 4:59, or 1:04:59 from an hour up.
    #[default]
    Auto,
    /// 0:04:59.
    Hours,
    /// 64:59: minutes only.
    Minutes,
}

impl TimerFormat {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Hours, Self::Minutes];

    pub fn parse(value: &str) -> Self {
        match value {
            "h:mm:ss" => Self::Hours,
            "mm:ss" => Self::Minutes,
            _ => Self::Auto,
        }
    }

    /// The property value.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Hours => "h:mm:ss",
            Self::Minutes => "mm:ss",
        }
    }

    /// `seconds` written in this format; overtime gets a minus sign.
    pub fn write(self, seconds: i64) -> String {
        let sign = if seconds < 0 { "-" } else { "" };
        let s = seconds.unsigned_abs();
        let (h, m, sec) = (s / 3600, (s / 60) % 60, s % 60);
        match self {
            Self::Hours => format!("{sign}{h}:{m:02}:{sec:02}"),
            Self::Minutes => format!("{sign}{}:{sec:02}", s / 60),
            Self::Auto if h > 0 => format!("{sign}{h}:{m:02}:{sec:02}"),
            Self::Auto => format!("{sign}{m}:{sec:02}"),
        }
    }
}

/// How the clock is written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClockFormat {
    /// 14:05
    #[default]
    H24,
    /// 14:05:32
    H24Seconds,
    /// 2:05 PM
    H12,
    /// 2:05:32 PM
    H12Seconds,
}

impl ClockFormat {
    pub const ALL: [Self; 4] = [Self::H24, Self::H24Seconds, Self::H12, Self::H12Seconds];

    pub fn parse(value: &str) -> Self {
        match value {
            "HH:mm:ss" => Self::H24Seconds,
            "h:mm a" => Self::H12,
            "h:mm:ss a" => Self::H12Seconds,
            _ => Self::H24,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::H24 => "HH:mm",
            Self::H24Seconds => "HH:mm:ss",
            Self::H12 => "h:mm a",
            Self::H12Seconds => "h:mm:ss a",
        }
    }

    fn has_seconds(self) -> bool {
        matches!(self, Self::H24Seconds | Self::H12Seconds)
    }

    /// The time of day `wall_ms` (since midnight) in this format.
    pub fn write(self, wall_ms: u64) -> String {
        let s = (wall_ms % DAY_MS) / 1000;
        let (h, m, sec) = (s / 3600, (s / 60) % 60, s % 60);
        let h12 = if h % 12 == 0 { 12 } else { h % 12 };
        let am_pm = if h < 12 { "AM" } else { "PM" };
        match self {
            Self::H24 => format!("{h:02}:{m:02}"),
            Self::H24Seconds => format!("{h:02}:{m:02}:{sec:02}"),
            Self::H12 => format!("{h12}:{m:02} {am_pm}"),
            Self::H12Seconds => format!("{h12}:{m:02}:{sec:02} {am_pm}"),
        }
    }

    /// How long until the written time changes.
    pub fn next_change_in_ms(self, wall_ms: u64) -> u64 {
        let unit = if self.has_seconds() { 1000 } else { 60_000 };
        unit - wall_ms % unit
    }
}

/// What a stage message shows: a saved message, or text typed for the
/// moment (the dock's quick message).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum MessageContent {
    Saved { message: MessageId },
    Text { text: String },
}

impl MessageContent {
    /// Its text (`None`: the saved message was deleted).
    pub fn text<'a>(&'a self, project: &'a Project) -> Option<&'a str> {
        match self {
            Self::Saved { message } => project.messages.get(message).map(|m| m.text.as_str()),
            Self::Text { text } => Some(text),
        }
    }
}

/// The stage message on air. One at a time: showing another replaces it
/// (Samuel, 2026-12-12), crossfading from `previous` since `since_ms`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MessageLive {
    #[serde(default)]
    pub current: Option<MessageContent>,
    #[serde(default)]
    pub previous: Option<MessageContent>,
    #[serde(default)]
    pub since_ms: u64,
}

impl MessageLive {
    /// Shows `content` (or hides with `None`) at `now_ms`.
    pub fn change(&mut self, content: Option<MessageContent>, now_ms: u64) {
        if content == self.current {
            return;
        }
        self.previous = self.current.take();
        self.current = content;
        self.since_ms = now_ms;
    }
}

/// How far a content crossfade of `fade_ms` that started at `since_ms` is,
/// from 0 to 1.
pub fn fade_progress(since_ms: u64, now_ms: u64, fade_ms: u32) -> f32 {
    if fade_ms == 0 {
        return 1.0;
    }
    (now_ms.saturating_sub(since_ms) as f32 / fade_ms as f32).clamp(0.0, 1.0)
}

/// A message's text with every `{Timer name}` replaced by that timer's time
/// (case-insensitive; unknown names stay as typed), and when the result
/// changes next by itself (`None`: never).
pub fn expand_timers(
    text: &str,
    project: &Project,
    live: &LiveState,
    now_ms: u64,
    wall_ms: u64,
) -> (String, Option<u64>) {
    let mut out = String::with_capacity(text.len());
    let mut next: Option<u64> = None;
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let name = after[..close].trim();
        match project
            .timers
            .values()
            .find(|t| t.name.trim().eq_ignore_ascii_case(name))
        {
            Some(timer) => {
                let reading = read(timer, &live.timer(timer.id), now_ms, wall_ms);
                out.push_str(&TimerFormat::Auto.write(reading.seconds()));
                if let Some(wait) = reading.next_change_in_ms() {
                    next = Some(next.map_or(wait, |n| n.min(wait)));
                }
            }
            None => out.push_str(&rest[open..open + close + 2]),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    (out, next)
}

/// When the next running countdown reaches zero, in [`crate::clock::now_ms`]
/// time (`None`: none will).
pub fn next_end_ms(project: &Project, live: &LiveState, now_ms: u64) -> Option<u64> {
    project
        .timers
        .values()
        .filter(|t| matches!(t.kind, TimerKind::Countdown { .. }))
        .filter_map(|t| {
            let state = live.timers.get(&t.id)?;
            if !state.running || state.ended {
                return None;
            }
            let left = read(t, state, now_ms, 0).ms;
            Some(now_ms + u64::try_from(left).unwrap_or(0))
        })
        .min()
}

/// Marks the running countdowns that reached zero as ended, and stops those
/// without overrun at 0:00. Returns them, to report each end once.
pub fn end_timers(project: &Project, live: &mut LiveState, now_ms: u64) -> Vec<TimerId> {
    let mut ended = Vec::new();
    for timer in project.timers.values() {
        let TimerKind::Countdown { seconds } = timer.kind else {
            continue;
        };
        let Some(state) = live.timers.get_mut(&timer.id) else {
            continue;
        };
        if !state.running || state.ended || read(timer, state, now_ms, 0).ms > 0 {
            continue;
        }
        if timer.overrun {
            state.ended = true;
        } else {
            *state = TimerLive {
                ended: true,
                ..TimerLive::at(i64::from(seconds) * 1000, now_ms, false)
            };
        }
        ended.push(timer.id);
    }
    ended
}

/// The live actions on a timer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerAction {
    Start,
    Stop,
    Reset,
    /// Shows this many seconds: left on a countdown, counted on a stopwatch.
    Set(i64),
    /// Adds seconds (left on a countdown, counted on a stopwatch).
    Adjust(i64),
}

/// `action` applied to a countdown or stopwatch at `now_ms`.
pub fn act(timer: &TimerDef, state: &TimerLive, action: TimerAction, now_ms: u64) -> TimerLive {
    let duration_ms = match timer.kind {
        TimerKind::Countdown { seconds } => Some(i64::from(seconds) * 1000),
        _ => None,
    };
    let elapsed = state.elapsed_at(now_ms);
    let limit = MAX_SECONDS * 1000;
    // Elapsed time for `shown` ms on the display.
    let elapsed_for = |shown: i64| match duration_ms {
        Some(d) => {
            let lowest = if timer.overrun { -limit } else { 0 };
            d - shown.clamp(lowest, limit)
        }
        None => shown.clamp(0, limit),
    };
    let shown = read(timer, state, now_ms, 0).ms;
    let mut next = match action {
        TimerAction::Start => {
            // A countdown stopped at 0:00 starts again from the top.
            let restart = duration_ms.is_some() && !timer.overrun && shown <= 0;
            TimerLive::at(if restart { 0 } else { elapsed }, now_ms, true)
        }
        TimerAction::Stop => TimerLive::at(elapsed, now_ms, false),
        TimerAction::Reset => TimerLive::default(),
        TimerAction::Set(seconds) => TimerLive::at(
            elapsed_for(seconds.saturating_mul(1000)),
            now_ms,
            state.running,
        ),
        TimerAction::Adjust(seconds) => TimerLive::at(
            elapsed_for(shown.saturating_add(seconds.saturating_mul(1000))),
            now_ms,
            state.running,
        ),
    };
    next.ended = duration_ms.is_some() && read(timer, &next, now_ms, 0).ms <= 0;
    if next.ended && !timer.overrun {
        next.running = false;
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{StageMessage, TimerDef};

    fn timer(kind: TimerKind, overrun: bool) -> TimerDef {
        TimerDef {
            id: TimerId::new(),
            name: "Countdown".into(),
            kind,
            overrun,
        }
    }

    #[test]
    fn countdowns_round_up_and_stop_at_zero_without_overrun() {
        let t = timer(TimerKind::Countdown { seconds: 300 }, false);
        let started = act(&t, &TimerLive::default(), TimerAction::Start, 1000);
        let at = |now| read(&t, &started, now, 0);
        assert_eq!(at(1000).seconds(), 300);
        assert_eq!(TimerFormat::Auto.write(at(1000).seconds()), "5:00");
        assert_eq!(at(1001).seconds(), 300, "5:00 until a full second has gone");
        assert_eq!(at(2000).seconds(), 299);
        assert_eq!(at(1300).next_change_in_ms(), Some(700));
        assert_eq!(at(301_000).seconds(), 0);
        assert!(at(301_000).ended && !at(301_000).running);
        assert_eq!(at(400_000).ms, 0, "no overtime without overrun");
        assert_eq!(at(400_000).next_change_in_ms(), None);
    }

    #[test]
    fn overrun_counts_into_overtime() {
        let t = timer(TimerKind::Countdown { seconds: 10 }, true);
        let s = act(&t, &TimerLive::default(), TimerAction::Start, 0);
        assert_eq!(read(&t, &s, 10_500, 0).seconds(), 0);
        let over = read(&t, &s, 12_000, 0);
        assert!(over.ended && over.running);
        assert_eq!(TimerFormat::Auto.write(over.seconds()), "-0:02");
    }

    #[test]
    fn start_stop_set_adjust_and_reset() {
        let t = timer(TimerKind::Countdown { seconds: 60 }, false);
        let s = act(&t, &TimerLive::default(), TimerAction::Start, 0);
        let s = act(&t, &s, TimerAction::Stop, 10_000);
        assert_eq!(read(&t, &s, 99_000, 0).seconds(), 50, "stopped stays");
        let s = act(&t, &s, TimerAction::Adjust(60), 99_000);
        assert_eq!(read(&t, &s, 99_000, 0).seconds(), 110);
        let s = act(&t, &s, TimerAction::Set(5), 99_000);
        assert_eq!(read(&t, &s, 99_000, 0).seconds(), 5);
        let s = act(&t, &s, TimerAction::Adjust(-60), 99_000);
        assert_eq!(read(&t, &s, 99_000, 0).seconds(), 0);
        assert!(s.ended && !s.running);
        // Start at 0:00 starts over.
        let s = act(&t, &s, TimerAction::Start, 100_000);
        assert_eq!(read(&t, &s, 100_000, 0).seconds(), 60);
        assert!(s.running && !s.ended);
        assert_eq!(act(&t, &s, TimerAction::Reset, 0), TimerLive::default());

        let w = timer(TimerKind::Stopwatch, false);
        let s = act(&w, &TimerLive::default(), TimerAction::Start, 0);
        let r = read(&w, &s, 61_400, 0);
        assert_eq!((r.seconds(), r.next_change_in_ms()), (61, Some(600)));
        let s = act(&w, &s, TimerAction::Adjust(-100), 61_400);
        assert_eq!(read(&w, &s, 61_400, 0).seconds(), 0, "never below zero");
    }

    #[test]
    fn countdowns_to_a_time_follow_the_wall_clock() {
        let t = timer(
            TimerKind::CountdownTo {
                time: "10:00".into(),
            },
            false,
        );
        let wall = parse_time_of_day("09:55:30").unwrap();
        let r = read(&t, &TimerLive::default(), 0, wall);
        assert_eq!(TimerFormat::Auto.write(r.seconds()), "4:30");
        assert!(r.running);
        let late = read(&t, &TimerLive::default(), 0, wall + 3_600_000);
        assert_eq!((late.seconds(), late.ended), (0, true));
        assert_eq!(parse_time_of_day("24:00"), None);
        assert_eq!(parse_time_of_day("7:05"), Some(25_500_000));
        assert_eq!(parse_time_of_day("7:05:01:00"), None);
    }

    #[test]
    fn formats() {
        assert_eq!(TimerFormat::Auto.write(3725), "1:02:05");
        assert_eq!(TimerFormat::Hours.write(65), "0:01:05");
        assert_eq!(TimerFormat::Minutes.write(3725), "62:05");
        assert_eq!(TimerFormat::Auto.write(-75), "-1:15");
        let wall = parse_time_of_day("14:05:32").unwrap();
        assert_eq!(ClockFormat::H24.write(wall), "14:05");
        assert_eq!(ClockFormat::H24Seconds.write(wall), "14:05:32");
        assert_eq!(ClockFormat::H12.write(wall), "2:05 PM");
        assert_eq!(ClockFormat::H12Seconds.write(0), "12:00:00 AM");
        assert_eq!(ClockFormat::H24.next_change_in_ms(wall), 28_000);
        for f in TimerFormat::ALL {
            assert_eq!(TimerFormat::parse(f.as_str()), f);
        }
        for f in ClockFormat::ALL {
            assert_eq!(ClockFormat::parse(f.as_str()), f);
        }
    }

    #[test]
    fn messages_expand_timer_names_and_engine_ends_countdowns() {
        let mut project = Project::default();
        let t = timer(TimerKind::Countdown { seconds: 90 }, false);
        let id = t.id;
        project.timers.insert(id, t);
        let mut live = LiveState::default();
        let def = &project.timers[&id];
        live.timers
            .insert(id, act(def, &TimerLive::default(), TimerAction::Start, 0));

        let (text, next) = expand_timers(
            "Starts in {countdown}. {Unknown} {",
            &project,
            &live,
            500,
            0,
        );
        assert_eq!(text, "Starts in 1:30. {Unknown} {");
        assert_eq!(next, Some(500));

        assert_eq!(next_end_ms(&project, &live, 1000), Some(90_000));
        assert!(end_timers(&project, &mut live, 89_999).is_empty());
        assert_eq!(end_timers(&project, &mut live, 90_000), vec![id]);
        assert!(end_timers(&project, &mut live, 95_000).is_empty(), "once");
        let state = live.timer(id);
        assert!(state.ended && !state.running);
        assert_eq!(next_end_ms(&project, &live, 95_000), None);

        let message = StageMessage {
            id: MessageId::new(),
            name: "Kids".into(),
            text: "Parents of {Countdown}".into(),
        };
        let content = MessageContent::Saved {
            message: message.id,
        };
        assert_eq!(content.text(&project), None, "not saved yet");
        project.messages.insert(message.id, message);
        assert_eq!(content.text(&project), Some("Parents of {Countdown}"));

        let mut shown = MessageLive::default();
        shown.change(Some(content.clone()), 100);
        shown.change(Some(content.clone()), 200);
        assert_eq!((shown.previous.clone(), shown.since_ms), (None, 100));
        shown.change(None, 300);
        assert_eq!(shown.previous, Some(content));
        assert_eq!(fade_progress(300, 450, 300), 0.5);
        assert_eq!(fade_progress(300, 450, 0), 1.0);
    }
}
