//! The inspector's Text style section (M3-02, M3-04): every style property
//! of a text-based element (text, timer, clock, stage message, lyrics,
//! Bible). On a layer each value is inherited from the element or
//! overridden for that placement; on an element it is the global default.
//!
//! Font (FB-52): the family, then its typeface (Light, SemiBold, Bold
//! Italic… as this Mac has them), then a row of quick toggles (bold,
//! italic, underline, strikethrough) with the size, as in ProPresenter.

use std::sync::OnceLock;

use egui::RichText;
use probs_core::Command;
use probs_core::command::Ref;
use probs_core::ids::{ItemId, SourceId};
use probs_core::model::SourceKind;
use probs_core::props::{PropValue, PropertyBag, Rgba, keys};
use probs_core::timers;
use probs_render::text::{FontFace, FontFamily};

use super::prop_editor_wide;
use crate::fonts;
use crate::i18n::t;
use crate::kit::{self, DotAction, Num, Seg};
use crate::symbols::Sym;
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
        .flat_map(|(_, _, rows)| rows.into_iter().flat_map(|row| row.keys()))
        .collect()
}

/// A style value from `props`, or the built-in one where none is set.
pub(super) fn style_value(kind: &SourceKind, props: &PropertyBag, key: &str) -> Option<PropValue> {
    props.get(key).cloned().or_else(|| built_in(kind, key))
}

/// The keys this section edits; the generic property list leaves them out.
pub(super) const STYLE_KEYS: [&str; 33] = [
    keys::FONT_FAMILY,
    keys::FONT_WEIGHT,
    keys::FONT_SIZE,
    keys::COLOR,
    keys::BOLD,
    keys::ITALIC,
    keys::UNDERLINE,
    keys::STRIKETHROUGH,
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
    /// The family's faces (FB-52): sets the weight and italic.
    Typeface,
    /// Bold, italic, underline and strikethrough toggles and the size
    /// (FB-52).
    Quick,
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
    /// More keys the row edits, with their own values (the quick toggles).
    also: &'static [&'static str],
}

impl Row {
    /// Every key the row edits.
    fn keys(&self) -> impl Iterator<Item = &'static str> + use<> {
        std::iter::once(self.key).chain(self.also.iter().copied())
    }
}

fn row(key: &'static str, label: &'static str, editor: Editor) -> Row {
    Row {
        key,
        label,
        editor,
        also: &[],
    }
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
                row(keys::FONT_WEIGHT, "style-typeface", Editor::Typeface),
                Row {
                    also: &[
                        keys::ITALIC,
                        keys::UNDERLINE,
                        keys::STRIKETHROUGH,
                        keys::FONT_SIZE,
                    ],
                    ..row(keys::BOLD, "style-quick", Editor::Quick)
                },
                row(keys::COLOR, "style-colour", Editor::Plain),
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

/// This Mac's font families with their faces, and their names for the
/// family list.
struct FontList {
    names: Vec<String>,
    families: Vec<FontFamily>,
}

/// The font list, made once in the background (`None` until then).
fn font_list() -> Option<&'static FontList> {
    static FONTS: OnceLock<FontList> = OnceLock::new();
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(|| {
        let _ = std::thread::Builder::new()
            .name("probs-font-list".into())
            .spawn(|| {
                let families = probs_render::text::font_families();
                let names = families.iter().map(|f| f.name.clone()).collect();
                let _ = FONTS.set(FontList { names, families });
            });
    });
    FONTS.get()
}

/// The font families of this Mac (empty until they are listed).
fn families() -> &'static [String] {
    font_list().map_or(&[], |list| list.names.as_slice())
}

/// The faces of a family (empty while listing, or for a font this Mac
/// doesn't have).
fn faces_of(family: &str) -> &'static [FontFace] {
    font_list()
        .and_then(|list| {
            list.families
                .iter()
                .find(|f| f.name.eq_ignore_ascii_case(family))
        })
        .map_or(&[], |f| f.faces.as_slice())
}

/// The face of `faces` the text is drawn with: the same slant if there is
/// one, then the nearest weight (as the renderer picks it).
fn nearest(faces: &[FontFace], wanted: FontFace) -> Option<FontFace> {
    faces
        .iter()
        .copied()
        .min_by_key(|f| (f.italic != wanted.italic, f.weight.abs_diff(wanted.weight)))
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

/// Something drawn first in one of the sections, by its title key: the
/// TIMER section's "Shows" row (FB-56).
pub(super) type Lead<'a> = Option<(&'static str, &'a mut dyn FnMut(&mut egui::Ui))>;

/// Draws the section; returns the commands its edits make.
pub(super) fn editor(
    ui: &mut egui::Ui,
    kind: &SourceKind,
    defaults: &PropertyBag,
    overrides: Option<&PropertyBag>,
    target: Target,
    mut lead: Lead<'_>,
) -> Vec<Command> {
    let mut out = Vec::new();
    let salt = match target {
        Target::Item { item, .. } => egui::Id::unique(("style", item)),
        Target::Source(source) => egui::Id::unique(("style", source)),
    };
    for (title, open, rows) in groups(kind) {
        kit::section(ui, title, t(title), open, |ui| {
            if let Some((key, draw)) = &mut lead
                && *key == title
            {
                draw(ui);
            }
            let sides = each_side(ui, salt, defaults, overrides);
            for row in rows {
                if SIDES.contains(&row.key) && !sides {
                    continue;
                }
                style_row(ui, &row, kind, defaults, overrides, target, &mut out);
                if row.key == keys::PADDING {
                    sides_switch(ui, salt, sides, overrides, target, &mut out);
                }
            }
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
    let mut on = sides;
    let (_, switched) = kit::row(ui, None, "", |ui| {
        ui.checkbox(&mut on, t("style-padding-sides")).changed()
    });
    if switched {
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
    let value_of = |key: &str| effective(kind, defaults, overrides, key);
    let Some(value) = value_of(row.key) else {
        return;
    };
    // The row's keys this layer (or element) sets itself.
    let set_here: Vec<&'static str> = row
        .keys()
        .filter(|key| match overrides {
            Some(o) => o.contains(key),
            None => defaults.contains(key),
        })
        .collect();
    let on_layer = matches!(target, Target::Item { .. });
    let id = egui::Id::unique(("style-value", row.key)).with(match target {
        Target::Item { item, .. } => item.to_string(),
        Target::Source(source) => source.to_string(),
    });
    let (action, edits) = kit::row(
        ui,
        Some((!set_here.is_empty(), on_layer)),
        t(row.label),
        |ui| value_editor(ui, id, &row.editor, row.key, &value, &value_of),
    );
    let set = |key: &str, value: PropValue| match target {
        Target::Item { item, .. } => Command::ItemSetOverride {
            item,
            key: key.to_owned(),
            value,
        },
        Target::Source(source) => Command::SourceSetProp {
            source: Ref::from(source),
            key: key.to_owned(),
            value,
        },
    };
    push_all(
        out,
        edits
            .into_iter()
            .map(|(key, value)| set(key, value))
            .collect(),
    );
    let reset = |key: &str| match target {
        Target::Item { item, .. } => Command::ItemResetOverride {
            item,
            key: key.to_owned(),
        },
        Target::Source(source) => Command::SourceRemoveProp {
            source: Ref::from(source),
            key: key.to_owned(),
        },
    };
    match (action, target) {
        (Some(DotAction::Reset), _) => {
            push_all(out, set_here.iter().map(|key| reset(key)).collect());
        }
        (Some(DotAction::UseEverywhere), Target::Item { item, source }) => {
            let mut commands = Vec::new();
            for key in &set_here {
                if let Some(value) = value_of(key) {
                    commands.push(Command::SourceSetProp {
                        source: Ref::from(source),
                        key: (*key).to_owned(),
                        value,
                    });
                    commands.push(Command::ItemResetOverride {
                        item,
                        key: (*key).to_owned(),
                    });
                }
            }
            push_all(out, commands);
        }
        _ => {}
    }
}

/// The value of `key` shown here: the layer's own, else the element's,
/// else the built-in one.
fn effective(
    kind: &SourceKind,
    defaults: &PropertyBag,
    overrides: Option<&PropertyBag>,
    key: &str,
) -> Option<PropValue> {
    let value = overrides
        .and_then(|o| o.get(key))
        .or_else(|| defaults.get(key))
        .cloned();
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
    value.or_else(|| built_in(kind, key))
}

/// Adds the commands of one edit: several as one undo step.
fn push_all(out: &mut Vec<Command>, mut commands: Vec<Command>) {
    match commands.len() {
        0 => {}
        1 => out.append(&mut commands),
        _ => out.push(Command::Batch { commands }),
    }
}

/// Draws a row's editor; returns the values it changed.
fn value_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    editor: &Editor,
    key: &'static str,
    value: &PropValue,
    value_of: &dyn Fn(&str) -> Option<PropValue>,
) -> Vec<(&'static str, PropValue)> {
    let one = |picked: Option<PropValue>| picked.map(|v| (key, v)).into_iter().collect();
    match (editor, value) {
        (Editor::Typeface, PropValue::Number(weight)) => typeface_editor(ui, id, *weight, value_of),
        (Editor::Quick, _) => quick_editor(ui, id, value_of),
        (Editor::Family, PropValue::Text(current)) => {
            let mut picked = None;
            let key = id.with("type-select");
            let shown = egui::ComboBox::from_id_salt(id)
                .selected_text(current.as_str())
                .width(ui.available_width())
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
            one(picked)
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
            let decimals = if *speed < 0.1 {
                2
            } else {
                usize::from(n.fract() != 0.0)
            };
            let num = Num {
                decimals,
                suffix,
                min: *min,
                max: *max,
                step: if *speed < 0.1 { 0.05 } else { 1.0 },
            };
            one(kit::number(ui, id, *n, &num, 78.0).map(PropValue::Number))
        }
        (Editor::Choice(choices), PropValue::Text(current))
            if key == keys::ALIGN || key == keys::VALIGN =>
        {
            let sym = |value: &str| match value {
                "left" => Sym::TextLeft,
                "center" => Sym::TextCentre,
                "right" => Sym::TextRight,
                "top" => Sym::AlignTop,
                "middle" => Sym::AlignMiddle,
                _ => Sym::AlignBottom,
            };
            let options: Vec<(&str, Seg<'_>)> = choices
                .iter()
                .map(|(value, label)| (value.as_str(), Seg::Icon(sym(value), t(label))))
                .collect();
            one(
                kit::segmented(ui, Some(current.as_str()), &options, Some(108.0))
                    .map(|picked| PropValue::Text(picked.to_owned())),
            )
        }
        (Editor::Choice(choices), PropValue::Text(current)) => {
            let mut picked = None;
            let shown = choices
                .iter()
                .find(|(v, _)| v == current)
                .map_or(current.as_str(), |(_, label)| t(label));
            egui::ComboBox::from_id_salt(id)
                .selected_text(shown)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for (v, label) in choices {
                        if ui.selectable_label(v == current, t(label)).clicked() {
                            picked = Some(PropValue::Text(v.clone()));
                        }
                    }
                });
            one(picked)
        }
        (Editor::Format(presets), PropValue::Text(current)) => {
            one(format_editor(ui, id, presets, current))
        }
        _ => one(prop_editor_wide(ui, id, value, ui.available_width())),
    }
}

fn flag(value_of: &dyn Fn(&str) -> Option<PropValue>, key: &str) -> bool {
    matches!(value_of(key), Some(PropValue::Bool(true)))
}

fn number(value_of: &dyn Fn(&str) -> Option<PropValue>, key: &str, or: f64) -> f64 {
    match value_of(key) {
        Some(PropValue::Number(n)) if n.is_finite() => n,
        _ => or,
    }
}

/// The family's faces (FB-52). Picking one sets the weight and the slant,
/// and turns Bold off, so the text shows that face.
fn typeface_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    weight: f64,
    value_of: &dyn Fn(&str) -> Option<PropValue>,
) -> Vec<(&'static str, PropValue)> {
    let family = match value_of(keys::FONT_FAMILY) {
        Some(PropValue::Text(family)) => family,
        _ => String::new(),
    };
    let (bold, italic) = (flag(value_of, keys::BOLD), flag(value_of, keys::ITALIC));
    let weight = weight.clamp(1.0, 1000.0).round() as u16;
    let wanted = FontFace {
        weight: if bold { weight.max(700) } else { weight },
        italic,
    };
    let faces = faces_of(&family);
    let current = nearest(faces, wanted).unwrap_or(wanted);
    let mut edits = Vec::new();
    egui::ComboBox::from_id_salt(id)
        .selected_text(current.name())
        .width(ui.available_width())
        .show_ui(ui, |ui| {
            if faces.is_empty() {
                let note = if font_list().is_none() {
                    t("style-fonts-loading")
                } else {
                    t("style-no-faces")
                };
                ui.label(RichText::new(note).color(palette::TEXT_DIM));
            }
            for face in faces {
                if ui.selectable_label(*face == current, face.name()).clicked() && *face != current
                {
                    edits.push((keys::FONT_WEIGHT, PropValue::Number(f64::from(face.weight))));
                    if face.italic != italic {
                        edits.push((keys::ITALIC, PropValue::Bool(face.italic)));
                    }
                    if bold {
                        edits.push((keys::BOLD, PropValue::Bool(false)));
                    }
                }
            }
        });
    edits
}

/// Bold, italic, underline and strikethrough toggles, then the size
/// (FB-52). Bold is on for a Bold (or heavier) face too; turning it off
/// then goes back to Regular.
fn quick_editor(
    ui: &mut egui::Ui,
    id: egui::Id,
    value_of: &dyn Fn(&str) -> Option<PropValue>,
) -> Vec<(&'static str, PropValue)> {
    let mut edits = Vec::new();
    let weight = number(value_of, keys::FONT_WEIGHT, 400.0);
    let bold = flag(value_of, keys::BOLD);
    let on = bold || weight >= 700.0;
    let flags = [
        (
            on,
            RichText::new("B").font(fonts::semibold(13.0)),
            t("style-bold"),
        ),
        (
            flag(value_of, keys::ITALIC),
            RichText::new("I").italics(),
            t("style-italic"),
        ),
        (
            flag(value_of, keys::UNDERLINE),
            RichText::new("U").underline(),
            t("style-underline"),
        ),
        (
            flag(value_of, keys::STRIKETHROUGH),
            RichText::new("S").strikethrough(),
            t("style-strikethrough"),
        ),
    ];
    match kit::toggles(ui, &flags) {
        Some(0) if !on => edits.push((keys::BOLD, PropValue::Bool(true))),
        Some(0) => {
            if bold {
                edits.push((keys::BOLD, PropValue::Bool(false)));
            }
            if weight >= 700.0 {
                edits.push((keys::FONT_WEIGHT, PropValue::Number(400.0)));
            }
        }
        Some(i) => {
            let key = [keys::ITALIC, keys::UNDERLINE, keys::STRIKETHROUGH][i - 1];
            edits.push((key, PropValue::Bool(!flags[i].0)));
        }
        None => {}
    }
    let size = number(value_of, keys::FONT_SIZE, 64.0);
    let num = Num::whole(1.0, 2000.0).suffix(" px");
    if let Some(size) = kit::number(
        ui,
        id.with("size"),
        size,
        &num,
        ui.available_width().min(78.0),
    ) {
        edits.push((keys::FONT_SIZE, PropValue::Number(size)));
    }
    edits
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
            .width(ui.available_width())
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
    fn the_typeface_shown_is_the_face_the_text_is_drawn_with() {
        let face = |weight, italic| FontFace { weight, italic };
        let faces = [
            face(300, false),
            face(400, false),
            face(400, true),
            face(700, false),
        ];
        // A SemiBold the family lacks: the nearest weight.
        assert_eq!(nearest(&faces, face(600, false)), Some(face(700, false)));
        // Italic wins over weight when the family has an italic.
        assert_eq!(nearest(&faces, face(700, true)), Some(face(400, true)));
        assert_eq!(nearest(&[], face(400, false)), None);
    }

    #[test]
    fn edits_of_several_values_are_one_step() {
        let set = |key: &str| Command::SourceSetProp {
            source: Ref::from("Title"),
            key: key.into(),
            value: PropValue::Bool(true),
        };
        let mut out = Vec::new();
        push_all(&mut out, vec![set(keys::BOLD)]);
        push_all(&mut out, vec![]);
        push_all(&mut out, vec![set(keys::FONT_WEIGHT), set(keys::ITALIC)]);
        assert_eq!(out.len(), 2);
        assert!(matches!(&out[1], Command::Batch { commands } if commands.len() == 2));
    }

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
                    for key in row.keys() {
                        assert!(STYLE_KEYS.contains(&key), "{key} is not a style key");
                        // A side's padding falls back to all sides' (FB-38).
                        assert!(
                            built_in(kind, key).is_some() || SIDES.contains(&key),
                            "{key} has no default"
                        );
                    }
                    if let Editor::Choice(choices) = row.editor {
                        for (_, label) in choices {
                            assert_ne!(t(label), label, "missing from en.ftl");
                        }
                    }
                }
            }
        }
        for hint in [
            "style-bold",
            "style-italic",
            "style-underline",
            "style-strikethrough",
            "style-size",
            "style-no-faces",
            "timer-element-hint",
            "clock-element-hint",
            "message-element-hint",
        ] {
            assert_ne!(t(hint), hint, "missing from en.ftl");
        }
    }
}
