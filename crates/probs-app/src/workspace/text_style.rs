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
use probs_core::timers::{ClockFormat, TimerFormat};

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
    )
}

/// The keys this section edits; the generic property list leaves them out.
pub(super) const STYLE_KEYS: [&str; 25] = [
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
                    Editor::Choice(
                        TimerFormat::ALL
                            .iter()
                            .map(|f| {
                                let label = match f {
                                    TimerFormat::Auto => "timer-format-auto",
                                    TimerFormat::Hours => "timer-format-hours",
                                    TimerFormat::Minutes => "timer-format-minutes",
                                };
                                (f.as_str().to_owned(), label)
                            })
                            .collect(),
                    ),
                ),
                row(keys::OVERRUN_COLOR, "style-overrun-colour", Editor::Plain),
            ],
        )),
        SourceKind::Clock => groups.push((
            "style-clock",
            true,
            vec![row(
                keys::FORMAT,
                "style-format",
                Editor::Choice(
                    ClockFormat::ALL
                        .iter()
                        .map(|f| {
                            let label = match f {
                                ClockFormat::H24 => "clock-format-24",
                                ClockFormat::H24Seconds => "clock-format-24-seconds",
                                ClockFormat::H12 => "clock-format-12",
                                ClockFormat::H12Seconds => "clock-format-12-seconds",
                            };
                            (f.as_str().to_owned(), label)
                        })
                        .collect(),
                ),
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
            SourceKind::Clock => ClockFormat::H24.as_str().into(),
            _ => TimerFormat::Auto.as_str().into(),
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
                        for row in rows {
                            style_row(ui, &row, kind, defaults, overrides, target, &mut out);
                            ui.end_row();
                        }
                    });
            });
    }
    out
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
            egui::ComboBox::from_id_salt(id)
                .selected_text(current.as_str())
                .width(150.0)
                .height(320.0)
                .show_ui(ui, |ui| {
                    let list = families();
                    if list.is_empty() {
                        ui.label(RichText::new(t("style-fonts-loading")).color(palette::TEXT_DIM));
                    }
                    for family in list {
                        if ui
                            .selectable_label(family == current, family.as_str())
                            .clicked()
                        {
                            picked = Some(PropValue::Text(family.clone()));
                        }
                    }
                });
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
        _ => prop_editor(ui, id, value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
                    assert!(
                        built_in(kind, row.key).is_some(),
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
