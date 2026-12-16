//! The inspector's Text style section (M3-02, M3-04): every style property
//! of a text-based element (text, timer, clock, stage message, lyrics,
//! Bible). On a layer each value is inherited from the element or
//! overridden for that placement; on an element it is the global default.

use std::sync::OnceLock;

use egui::RichText;
use probs_core::Command;
use probs_core::command::Ref;
use probs_core::ids::{ItemId, SourceId};
use probs_core::model::SourceKind;
use probs_core::props::{PropValue, PropertyBag, Rgba, keys};
use probs_core::timers;

use super::{override_dot, prop_editor, section};
use crate::i18n::t;
use crate::theme::palette;

/// Whether elements of `kind` are drawn as text.
pub(super) fn is_text(kind: &SourceKind) -> bool {
    matches!(
        kind,
        SourceKind::Text
            | SourceKind::Timer { .. }
            | SourceKind::Clock
            | SourceKind::StageMessage
            | SourceKind::LyricsCurrent
            | SourceKind::LyricsNext
            | SourceKind::BibleVerse
            | SourceKind::BibleReference
            | SourceKind::VideoCountdown { .. }
    )
}

/// The style keys an element of `kind` has (FB-32), as its Text style
/// section lists them.
pub(super) fn style_keys(kind: &SourceKind) -> Vec<&'static str> {
    groups(kind)
        .into_iter()
        .flat_map(|(_, _, rows)| rows.into_iter().map(|row| row.key))
        .collect()
}

/// A style value from `props`, or the built-in one where none is set.
pub(super) fn style_value(kind: &SourceKind, props: &PropertyBag, key: &str) -> Option<PropValue> {
    props.get(key).cloned().or_else(|| built_in(kind, key))
}

/// The keys this section edits; the generic property list leaves them out.
pub(super) const STYLE_KEYS: [&str; 30] = [
    keys::FONT_FAMILY,
    keys::FONT_SIZE,
    keys::COLOR,
    keys::BOLD,
    keys::ITALIC,
    keys::ALIGN,
    keys::VALIGN,
    keys::LINE_HEIGHT,
    keys::AUTO_FIT,
    keys::OUTLINE_WIDTH,
    keys::OUTLINE_COLOR,
    keys::SHADOW,
    keys::SHADOW_COLOR,
    keys::SHADOW_BLUR,
    keys::SHADOW_OFFSET,
    keys::BOX,
    keys::BOX_COLOR,
    keys::BOX_PADDING,
    keys::BOX_RADIUS,
    keys::FORMAT,
    keys::OVERRUN_COLOR,
    keys::FADE_MS,
    keys::LINES,
    keys::BOOK_NAMES,
    keys::SHOW_TRANSLATION,
    keys::PADDING,
    keys::PADDING_LEFT,
    keys::PADDING_RIGHT,
    keys::PADDING_TOP,
    keys::PADDING_BOTTOM,
];

/// The padding of each side (FB-38), shown under "Each side".
const SIDES: [&str; 4] = [
    keys::PADDING_LEFT,
    keys::PADDING_RIGHT,
    keys::PADDING_TOP,
    keys::PADDING_BOTTOM,
];

/// What the edits change.
#[derive(Clone, Copy)]
pub(super) enum Target {
    /// One placement (a layer) of `source`.
    Item { item: ItemId, source: SourceId },
    /// The element's global defaults.
    Source(SourceId),
}

enum Editor {
    Family,
    Number {
        min: f64,
        max: f64,
        speed: f64,
        suffix: &'static str,
    },
    Choice(Vec<(String, &'static str)>),
    /// A time format (FB-30): presets (value, label key), then Custom…
    /// with a pattern field.
    Format(&'static [(&'static str, &'static str)]),
    /// Colour and on/off use the generic editors.
    Plain,
}

struct Row {
    key: &'static str,
    label: &'static str,
    editor: Editor,
}

fn row(key: &'static str, label: &'static str, editor: Editor) -> Row {
    Row { key, label, editor }
}

fn px(max: f64) -> Editor {
    Editor::Number {
        min: 0.0,
        max,
        speed: 0.5,
        suffix: " px",
    }
}

/// The groups of rows for an element of `kind`.
fn groups(kind: &SourceKind) -> Vec<(&'static str, bool, Vec<Row>)> {
    let choice = |pairs: &[(&str, &'static str)]| {
        Editor::Choice(pairs.iter().map(|(v, l)| ((*v).to_owned(), *l)).collect())
    };
    let mut groups = vec![
        (
            "style-font",
            true,
            vec![
                row(keys::FONT_FAMILY, "style-family", Editor::Family),
                row(keys::FONT_SIZE, "style-size", px(2000.0)),
                row(keys::COLOR, "style-colour", Editor::Plain),
                row(keys::BOLD, "style-bold", Editor::Plain),
                row(keys::ITALIC, "style-italic", Editor::Plain),
            ],
        ),
        (
            "style-layout",
            true,
            vec![
                row(
                    keys::ALIGN,
                    "style-align",
                    choice(&[
                        ("left", "align-left"),
                        ("center", "align-center"),
                        ("right", "align-right"),
                    ]),
                ),
                row(
                    keys::VALIGN,
                    "style-valign",
                    choice(&[
                        ("top", "align-top"),
                        ("middle", "align-middle"),
                        ("bottom", "align-bottom"),
                    ]),
                ),
                row(
                    keys::LINE_HEIGHT,
                    "style-line-height",
                    Editor::Number {
                        min: 0.5,
                        max: 5.0,
                        speed: 0.01,
                        suffix: "×",
                    },
                ),
                row(keys::AUTO_FIT, "style-auto-fit", Editor::Plain),
                row(keys::PADDING, "style-text-padding", px(2000.0)),
                row(keys::PADDING_LEFT, "style-padding-left", px(2000.0)),
                row(keys::PADDING_RIGHT, "style-padding-right", px(2000.0)),
                row(keys::PADDING_TOP, "style-padding-top", px(2000.0)),
                row(keys::PADDING_BOTTOM, "style-padding-bottom", px(2000.0)),
            ],
        ),
        (
            "style-outline",
            false,
            vec![
                row(keys::OUTLINE_WIDTH, "style-width", px(200.0)),
                row(keys::OUTLINE_COLOR, "style-colour", Editor::Plain),
            ],
        ),
        (
            "style-shadow",
            false,
            vec![
                row(keys::SHADOW, "style-on", Editor::Plain),
                row(keys::SHADOW_COLOR, "style-colour", Editor::Plain),
                row(keys::SHADOW_BLUR, "style-blur", px(200.0)),
                row(keys::SHADOW_OFFSET, "style-offset", px(500.0)),
            ],
        ),
        (
            "style-box",
            false,
            vec![
                row(keys::BOX, "style-on", Editor::Plain),
                row(keys::BOX_COLOR, "style-colour", Editor::Plain),
                row(keys::BOX_PADDING, "style-padding", px(1000.0)),
                row(keys::BOX_RADIUS, "style-radius", px(1000.0)),
            ],
        ),
    ];
    match kind {
        SourceKind::Timer { .. } => groups.push((
            "style-timer",
            true,
            vec![
                row(
                    keys::FORMAT,
                    "style-format",
                    Editor::Format(&timers::TIMER_PRESETS),
                ),
                row(keys::OVERRUN_COLOR, "style-overrun-colour", Editor::Plain),
            ],
        )),
        SourceKind::VideoCountdown { .. } => groups.push((
            "style-timer",
            true,
            vec![row(
                keys::FORMAT,
                "style-format",
                Editor::Format(&timers::TIMER_PRESETS),
            )],
        )),
        SourceKind::Clock => groups.push((
            "style-clock",
            true,
            vec![row(
                keys::FORMAT,
                "style-format",
                Editor::Format(&timers::CLOCK_PRESETS),
            )],
        )),
        SourceKind::StageMessage
        | SourceKind::LyricsCurrent
        | SourceKind::LyricsNext
        | SourceKind::BibleVerse
        | SourceKind::BibleReference => groups.push((
            "style-change",
            true,
            vec![row(
                keys::FADE_MS,
                "style-fade",
                Editor::Number {
                    min: 0.0,
                    max: 10_000.0,
                    speed: 10.0,
                    suffix: " ms",
                },
            )],
        )),
        _ => {}
    }
    if matches!(kind, SourceKind::BibleReference) {
        groups.push((
            "style-reference",
            true,
            vec![
                row(
                    keys::BOOK_NAMES,
                    "style-book-names",
                    choice(&[("full", "book-names-full"), ("short", "book-names-short")]),
                ),
                row(
                    keys::SHOW_TRANSLATION,
                    "style-show-translation",
                    Editor::Plain,
                ),
            ],
        ));
    }
    if matches!(kind, SourceKind::LyricsNext) {
        groups.push((
            "style-next-lyrics",
            true,
            vec![row(
                keys::LINES,
                "style-next-shows",
                choice(&[
                    ("slide", "next-lines-slide"),
                    ("first_line", "next-lines-first"),
                ]),
            )],
        ));
    }
    groups
}

/// The value of `key` when neither the element nor the placement sets it.
fn built_in(kind: &SourceKind, key: &str) -> Option<PropValue> {
    match key {
        keys::FORMAT => Some(PropValue::Text(match kind {
            SourceKind::Clock => timers::CLOCK_FORMAT.into(),
            _ => timers::TIMER_FORMAT.into(),
        })),
        keys::OVERRUN_COLOR => Some(PropValue::Color(Rgba::rgb(0xff, 0x3b, 0x30))),
        keys::FADE_MS => Some(PropValue::Number(0.0)),
        keys::LINES => Some(PropValue::Text("slide".into())),
        keys::BOOK_NAMES => Some(PropValue::Text("full".into())),
        keys::SHOW_TRANSLATION => Some(PropValue::Bool(false)),
        _ => probs_render::text::default_prop(key),
    }
}

/// The font families of this Mac, listed once in the background (empty
/// until then).
fn families() -> &'static [String] {
    static FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("probs-font-list".into())
            .spawn(|| {
                let _ = FAMILIES.set(probs_render::text::font_families());
            });
    });
    FAMILIES.get().map_or(&[], Vec::as_slice)
}

/// Typing in an open list jumps to the first entry that starts with what
/// was typed, as in macOS menus (FB-24); a pause of this long starts over.
const TYPE_SELECT_RESET: f64 = 1.0;

/// The state of type-to-jump in an open list.
#[derive(Clone, Default)]
struct TypeSelect {
    typed: String,
    at: f64,
    index: Option<usize>,
    opened: bool,
}

/// What type-to-jump did this frame: the highlighted entry, whether to
/// scroll to it, and whether Return picked it.
struct Selected {
    index: Option<usize>,
    scroll: bool,
    enter: bool,
}

/// Reads typed letters, ↑, ↓ and Return in an open list (FB-24). On
/// opening, the list scrolls to the current entry.
fn type_select(
    ui: &mut egui::Ui,
    key: egui::Id,
    list: &[String],
    current: Option<usize>,
) -> Selected {
    use egui::{Event, Key, Modifiers};
    let mut state: TypeSelect = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let now = ui.input(|i| i.time);
    let (typed, down, up, enter) = ui.input_mut(|i| {
        let typed: String = i
            .events
            .iter()
            .filter_map(|e| match e {
                Event::Text(text) => Some(text.as_str()),
                _ => None,
            })
            .collect();
        (
            typed,
            i.consume_key(Modifiers::NONE, Key::ArrowDown),
            i.consume_key(Modifiers::NONE, Key::ArrowUp),
            i.consume_key(Modifiers::NONE, Key::Enter),
        )
    });
    let mut scroll = !state.opened && current.is_some();
    state.opened = true;
    if !typed.is_empty() {
        if now - state.at > TYPE_SELECT_RESET {
            state.typed.clear();
        }
        state.typed.push_str(&typed);
        state.at = now;
        if let Some(i) = jump(list, &state.typed) {
            state.index = Some(i);
            scroll = true;
        }
    }
    let last = list.len().saturating_sub(1);
    let from = state.index.or(current);
    if down {
        state.index = Some(from.map_or(0, |i| (i + 1).min(last)));
        scroll = true;
    }
    if up {
        state.index = Some(from.map_or(0, |i| i.saturating_sub(1)));
        scroll = true;
    }
    let index = state.index;
    ui.data_mut(|d| d.insert_temp(key, state));
    Selected {
        index: index.or(if scroll { current } else { None }),
        scroll,
        enter,
    }
}

/// The first entry that starts with `typed`, ignoring case.
fn jump(list: &[String], typed: &str) -> Option<usize> {
    let typed = typed.to_lowercase();
    list.iter()
        .position(|entry| entry.to_lowercase().starts_with(&typed))
}

/// Draws the section; returns the commands its edits make.
pub(super) fn editor(
    ui: &mut egui::Ui,
    kind: &SourceKind,
    defaults: &PropertyBag,
    overrides: Option<&PropertyBag>,
    target: Target,
) -> Vec<Command> {
    let mut out = Vec::new();
    section(ui, t("text-style"));
    let salt = match target {
        Target::Item { item, .. } => egui::Id::unique(("style", item)),
        Target::Source(source) => egui::Id::unique(("style", source)),
    };
    for (title, open, rows) in groups(kind) {
        egui::CollapsingHeader::new(t(title))
            .id_salt(salt.with(title))
            .default_open(open)
            .show(ui, |ui| {
                egui::Grid::new(salt.with((title, "grid")))
                    .num_columns(4)
                    .spacing([6.0, 4.0])
                    .show(ui, |ui| {
                        let sides = each_side(ui, salt, defaults, overrides);
                        for row in rows {
                            if SIDES.contains(&row.key) && !sides {
                                continue;
                            }
                            style_row(ui, &row, kind, defaults, overrides, target, &mut out);
                            ui.end_row();
                            if row.key == keys::PADDING {
                                sides_switch(ui, salt, sides, overrides, target, &mut out);
                                ui.end_row();
                            }
                        }
                    });
            });
    }
    out
}

/// Whether the padding rows of each side show (FB-38): switched on, or a
/// side has its own padding on this layer or element.
fn each_side(
    ui: &egui::Ui,
    salt: egui::Id,
    defaults: &PropertyBag,
    overrides: Option<&PropertyBag>,
) -> bool {
    let set = |bag: Option<&PropertyBag>| bag.is_some_and(|b| SIDES.iter().any(|k| b.contains(k)));
    set(Some(defaults))
        || set(overrides)
        || ui.data(|d| d.get_temp(salt.with("sides")).unwrap_or(false))
}

/// "Each side" under Padding: on shows a row per side; off takes this
/// layer's or element's own side paddings away again.
fn sides_switch(
    ui: &mut egui::Ui,
    salt: egui::Id,
    sides: bool,
    overrides: Option<&PropertyBag>,
    target: Target,
    out: &mut Vec<Command>,
) {
    ui.label("");
    ui.label("");
    let mut on = sides;
    if ui.checkbox(&mut on, t("style-padding-sides")).changed() {
        ui.data_mut(|d| d.insert_temp(salt.with("sides"), on));
        if !on {
            for key in SIDES {
                out.push(match target {
                    Target::Item { item, .. } if overrides.is_some_and(|o| o.contains(key)) => {
                        Command::ItemResetOverride {
                            item,
                            key: key.to_owned(),
                        }
                    }
                    Target::Item { .. } => continue,
                    Target::Source(source) => Command::SourceRemoveProp {
                        source: Ref::from(source),
                        key: key.to_owned(),
                    },
                });
            }
        }
    }
    ui.label("");
}

fn style_row(
    ui: &mut egui::Ui,
    row: &Row,
    kind: &SourceKind,
    defaults: &PropertyBag,
    overrides: Option<&PropertyBag>,
    target: Target,
    out: &mut Vec<Command>,
) {
    let key = row.key;
    let (value, set_here) = match overrides {
        Some(o) => match o.get(key) {
            Some(v) => (Some(v.clone()), true),
            None => (defaults.get(key).cloned(), false),
        },
        None => (defaults.get(key).cloned(), defaults.contains(key)),
    };
    // A side without its own padding shows the padding of all sides.
    let value = value.or_else(|| {
        SIDES.contains(&key).then(|| {
            overrides
                .and_then(|o| o.get(keys::PADDING))
                .or_else(|| defaults.get(keys::PADDING))
                .cloned()
                .unwrap_or(PropValue::Number(0.0))
        })
    });
    let Some(value) = value.or_else(|| built_in(kind, key)) else {
        return;
    };
    override_dot(ui, set_here);
    ui.label(RichText::new(t(row.label)).color(palette::TEXT_DIM));
    let id = egui::Id::unique(("style-value", key)).with(match target {
        Target::Item { item, .. } => item.to_string(),
        Target::Source(source) => source.to_string(),
    });
    if let Some(new) = value_editor(ui, id, &row.editor, &value) {
        out.push(match target {
            Target::Item { item, .. } => Command::ItemSetOverride {
                item,
                key: key.to_owned(),
                value: new,
            },
            Target::Source(source) => Command::SourceSetProp {
                source: Ref::from(source),
                key: key.to_owned(),
                value: new,
            },
        });
    }
    ui.horizontal(|ui| {
        if !set_here {
            return;
        }
        let (hint, reset) = match target {
            Target::Item { item, .. } => (
                t("reset-hint"),
                Command::ItemResetOverride {
                    item,
                    key: key.to_owned(),
                },
            ),
            Target::Source(source) => (
                t("style-reset-element-hint"),
                Command::SourceRemoveProp {
                    source: Ref::from(source),
                    key: key.to_owned(),
                },
            ),
        };
        if ui.small_button(t("reset")).on_hover_text(hint).clicked() {
            out.push(reset);
        }
        if let Target::Item { item, source } = target
            && ui
                .small_button(t("style-use-everywhere"))
                .on_hover_text(t("style-use-everywhere-hint"))
                .clicked()
        {
            out.push(Command::SourceSetProp {
                source: Ref::from(source),
                key: key.to_owned(),
                value: value.clone(),
            });
            out.push(Command::ItemResetOverride {
                item,
                key: key.to_owned(),
            });
        }
    });
}

fn value_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    editor: &Editor,
    value: &PropValue,
) -> Option<PropValue> {
    match (editor, value) {
        (Editor::Family, PropValue::Text(current)) => {
            let mut picked = None;
            let key = id.with("type-select");
            let shown = egui::ComboBox::from_id_salt(id)
                .selected_text(current.as_str())
                .width(150.0)
                .height(320.0)
                .show_ui(ui, |ui| {
                    let list = families();
                    if list.is_empty() {
                        ui.label(RichText::new(t("style-fonts-loading")).color(palette::TEXT_DIM));
                    }
                    let at = list.iter().position(|f| f == current);
                    let select = type_select(ui, key, list, at);
                    for (i, family) in list.iter().enumerate() {
                        let on = select.index.map_or(family == current, |h| h == i);
                        let response = ui.selectable_label(on, family.as_str());
                        if select.scroll && select.index == Some(i) {
                            response.scroll_to_me(Some(egui::Align::Center));
                        }
                        if response.clicked() {
                            picked = Some(PropValue::Text(family.clone()));
                        }
                    }
                    if select.enter
                        && let Some(family) = select.index.and_then(|i| list.get(i))
                    {
                        picked = Some(PropValue::Text(family.clone()));
                        ui.close();
                    }
                });
            // Closed: the next opening starts afresh.
            if shown.inner.is_none() {
                ui.data_mut(|d| d.remove::<TypeSelect>(key));
            }
            picked
        }
        (
            Editor::Number {
                min,
                max,
                speed,
                suffix,
            },
            PropValue::Number(n),
        ) => {
            let mut n = *n;
            ui.add(
                egui::DragValue::new(&mut n)
                    .range(*min..=*max)
                    .speed(*speed)
                    .suffix(*suffix),
            )
            .changed()
            .then_some(PropValue::Number(n))
        }
        (Editor::Choice(choices), PropValue::Text(current)) => {
            let mut picked = None;
            let shown = choices
                .iter()
                .find(|(v, _)| v == current)
                .map_or(current.as_str(), |(_, label)| t(label));
            egui::ComboBox::from_id_salt(id)
                .selected_text(shown)
                .width(150.0)
                .show_ui(ui, |ui| {
                    for (v, label) in choices {
                        if ui.selectable_label(v == current, t(label)).clicked() {
                            picked = Some(PropValue::Text(v.clone()));
                        }
                    }
                });
            picked
        }
        (Editor::Format(presets), PropValue::Text(current)) => {
            format_editor(ui, id, presets, current)
        }
        _ => prop_editor(ui, id, value),
    }
}

/// A time format (FB-30): the presets, each shown with its example, and
/// Custom…, which shows the pattern in a text field below.
fn format_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    presets: &[(&str, &'static str)],
    current: &str,
) -> Option<PropValue> {
    let custom_key = id.with("custom");
    let preset = presets.iter().find(|(v, _)| *v == current);
    let mut custom = preset.is_none() || ui.data(|d| d.get_temp(custom_key).unwrap_or(false));
    let mut picked = None;
    ui.vertical(|ui| {
        let shown = match preset {
            Some((_, label)) if !custom => t(label),
            _ => t("format-custom"),
        };
        egui::ComboBox::from_id_salt(id)
            .selected_text(shown)
            .width(150.0)
            .show_ui(ui, |ui| {
                for (value, label) in presets {
                    let on = !custom && *value == current;
                    if ui.selectable_label(on, t(label)).clicked() {
                        picked = Some(PropValue::Text((*value).to_owned()));
                        custom = false;
                    }
                }
                ui.separator();
                if ui.selectable_label(custom, t("format-custom")).clicked() {
                    custom = true;
                }
            });
        if custom {
            let mut text = current.to_owned();
            let field = ui
                .add(
                    egui::TextEdit::singleline(&mut text)
                        .desired_width(150.0)
                        .hint_text("hh:mm:ss"),
                )
                .on_hover_text(t("format-custom-hint"));
            if field.changed() {
                picked = Some(PropValue::Text(text));
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(custom_key, custom));
    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_jumps_to_the_first_family_that_starts_with_it() {
        let list: Vec<String> = [
            "Arial",
            "Helvetica",
            "Helvetica Neue",
            "Inter",
            "JetBrains Mono",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(jump(&list, "h"), Some(1));
        assert_eq!(jump(&list, "HELVETICA "), Some(2), "case and spaces count");
        assert_eq!(jump(&list, "j"), Some(4));
        assert_eq!(jump(&list, "x"), None, "nothing starts with it");
    }

    #[test]
    fn letters_arrows_and_a_pause_move_the_highlight() {
        use egui::{Event, Key, Modifiers};
        let list: Vec<String> = [
            "Arial",
            "Helvetica",
            "Helvetica Neue",
            "Inter",
            "JetBrains Mono",
        ]
        .map(String::from)
        .to_vec();
        let ctx = egui::Context::default();
        let key = egui::Id::unique("type-select-test");
        let frame = |events: Vec<Event>, time: f64| {
            let input = egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut index = None;
            let mut output = ctx.run_ui(input, |ui| {
                let selected = type_select(ui, key, &list, Some(0));
                index = Some((selected.index, selected.enter));
            });
            output.textures_delta.clear();
            index.unwrap_or_default()
        };
        let text = |s: &str| Event::Text(s.to_owned());
        let press = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(
            frame(vec![], 0.0),
            (Some(0), false),
            "opens at the current one"
        );
        assert_eq!(frame(vec![text("h")], 0.2), (Some(1), false));
        assert_eq!(frame(vec![text("elvetica ")], 0.5), (Some(2), false));
        assert_eq!(
            frame(vec![text("i")], 2.0),
            (Some(3), false),
            "a pause starts over"
        );
        assert_eq!(frame(vec![press(Key::ArrowDown)], 2.1), (Some(4), false));
        assert_eq!(
            frame(vec![press(Key::ArrowDown)], 2.2),
            (Some(4), false),
            "stays at the end"
        );
        assert_eq!(frame(vec![press(Key::ArrowUp)], 2.3), (Some(3), false));
        assert_eq!(frame(vec![press(Key::Enter)], 2.4), (Some(3), true));
    }

    /// Labels reach `t` through variables, which the catalogue test cannot
    /// see: check them here.
    #[test]
    fn every_label_is_in_the_catalogue() {
        let kinds = [
            SourceKind::Text,
            SourceKind::Timer {
                timer: probs_core::ids::TimerId::new(),
            },
            SourceKind::Clock,
            SourceKind::StageMessage,
            SourceKind::VideoCountdown {
                video: Some(probs_core::ids::SourceId::new()),
            },
            SourceKind::VideoCountdown { video: None },
        ];
        for kind in &kinds {
            assert!(is_text(kind));
            for (title, _, rows) in groups(kind) {
                assert_ne!(t(title), title, "missing from en.ftl");
                for row in rows {
                    assert_ne!(t(row.label), row.label, "missing from en.ftl");
                    assert!(
                        STYLE_KEYS.contains(&row.key),
                        "{} is not a style key",
                        row.key
                    );
                    // A side's padding falls back to all sides' (FB-38).
                    assert!(
                        built_in(kind, row.key).is_some() || SIDES.contains(&row.key),
                        "{} has no default",
                        row.key
                    );
                    if let Editor::Choice(choices) = row.editor {
                        for (_, label) in choices {
                            assert_ne!(t(label), label, "missing from en.ftl");
                        }
                    }
                }
            }
        }
        for hint in [
            "timer-element-hint",
            "clock-element-hint",
            "message-element-hint",
        ] {
            assert_ne!(t(hint), hint, "missing from en.ftl");
        }
    }
}
