//! Physical outputs (M2-07, M2-15): which displays, sound devices, NDI
//! senders and DeckLink connectors show each screen.
//!
//! Bindings are stored per Mac, not in the project (ADR-009, ADR-011): the
//! same project opened at home and at church drives different hardware. A
//! screen can have several outputs; one without any is a placeholder.
//! Whether an output is *engaged* (actually showing the screen) is live
//! state, and every launch starts with all outputs disengaged.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::apply::{CommandError, Reply, resolve_screen};
use crate::command::Command;
use crate::ids::{OutputId, ScreenId};
use crate::live::LiveState;
use crate::model::Project;
use crate::persist::{self, PersistError};

/// Where an output sends its screen.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum OutputTarget {
    /// A display, by its stable UUID (it survives replugging and restarts).
    Display {
        uuid: String,
        /// The display's name when it was chosen, shown while it is missing.
        name: String,
    },
    /// A sound output (CoreAudio device): plays the screen's audio bus.
    AudioDevice {
        /// The device's stable identifier on this Mac.
        uid: String,
        name: String,
    },
    /// An NDI sender on the network (M7-04). Empty `name`: "ProBS – <screen>",
    /// following the screen's name.
    Ndi {
        #[serde(default)]
        name: String,
    },
    /// A DeckLink connector (M7-02): the screen over SDI or HDMI.
    #[serde(rename = "decklink")]
    DeckLink {
        /// The connector's id on this Mac (persistent across restarts).
        device: String,
        /// Its name when chosen ("DeckLink 8K Pro (1)"), shown while it is
        /// missing.
        name: String,
        /// The video mode's four-character code ("Hp50"); empty: the one
        /// that fits the screen's canvas and frame rate.
        #[serde(default, skip_serializing_if = "String::is_empty")]
        mode: String,
        /// How the screen sits in the mode's picture (FB-43).
        #[serde(default, skip_serializing_if = "DeckLinkPlacement::is_fit")]
        placement: DeckLinkPlacement,
    },
}

/// How a DeckLink output places its screen in the mode's picture (FB-43).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeckLinkPlacement {
    /// Scaled to fit, black around it where the shapes differ.
    #[default]
    Fit,
    /// Pixel for pixel at the top left, black to the right and below (an
    /// LED processor takes its part). With the screen's mode, the smallest
    /// mode at the screen's rate that holds the whole screen.
    TopLeft,
}

impl DeckLinkPlacement {
    pub fn is_fit(&self) -> bool {
        *self == Self::Fit
    }
}

impl OutputTarget {
    pub fn name(&self) -> &str {
        match self {
            Self::Display { name, .. }
            | Self::AudioDevice { name, .. }
            | Self::DeckLink { name, .. } => name,
            Self::Ndi { name } if name.is_empty() => "NDI",
            Self::Ndi { name } => name,
        }
    }

    /// The name an NDI sender of this screen goes by.
    pub fn ndi_name(&self, screen: &str) -> Option<String> {
        match self {
            Self::Ndi { name } if name.trim().is_empty() => Some(format!("ProBS – {screen}")),
            Self::Ndi { name } => Some(name.trim().to_owned()),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OutputBinding {
    pub id: OutputId,
    pub screen: ScreenId,
    pub target: OutputTarget,
}

/// This Mac's outputs, saved in `outputs.json` next to the settings.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Outputs {
    #[serde(default)]
    pub bindings: Vec<OutputBinding>,
}

impl Outputs {
    /// Reads the file; a missing or damaged file gives no outputs.
    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<(), PersistError> {
        persist::write_json(path, self)
    }

    /// The outputs of a screen.
    pub fn of(&self, screen: ScreenId) -> impl Iterator<Item = &OutputBinding> {
        self.bindings.iter().filter(move |b| b.screen == screen)
    }

    /// Whether anything is on air through an output of this project.
    pub fn any_engaged(&self, project: &Project, live: &LiveState) -> bool {
        self.bindings
            .iter()
            .any(|b| live.engaged.contains(&b.id) && project.screen(b.screen).is_some())
    }
}

/// Applies an output command (`output.*`). Returns whether the bindings
/// changed (and must be saved).
pub fn apply_output(
    outputs: &mut Outputs,
    project: &Project,
    live: &mut LiveState,
    command: &Command,
) -> Result<(Reply, bool), CommandError> {
    match command {
        Command::OutputAdd { screen, target } => {
            let screen = resolve_screen(project, screen)?;
            if outputs.of(screen).any(|b| b.target == *target) {
                return Err(CommandError::Invalid {
                    message: "this screen already uses that output".into(),
                });
            }
            if let OutputTarget::DeckLink { device, .. } = target
                && outputs.bindings.iter().any(
                    |b| matches!(&b.target, OutputTarget::DeckLink { device: d, .. } if d == device),
                )
            {
                return Err(CommandError::Invalid {
                    message: "that DeckLink connector is already an output".into(),
                });
            }
            let id = OutputId::new();
            outputs.bindings.push(OutputBinding {
                id,
                screen,
                target: target.clone(),
            });
            Ok((Reply::created(id), true))
        }
        Command::OutputUpdate { output, target } => {
            let binding = outputs
                .bindings
                .iter_mut()
                .find(|b| b.id == *output)
                .ok_or_else(|| not_found(output))?;
            if std::mem::discriminant(&binding.target) != std::mem::discriminant(target) {
                return Err(CommandError::Invalid {
                    message: "an output keeps its kind: remove it and add another".into(),
                });
            }
            let changed = binding.target != *target;
            binding.target = target.clone();
            Ok((Reply::default(), changed))
        }
        Command::OutputRemove { output } => {
            let before = outputs.bindings.len();
            outputs.bindings.retain(|b| b.id != *output);
            if outputs.bindings.len() == before {
                return Err(not_found(output));
            }
            live.engaged.remove(output);
            Ok((Reply::default(), true))
        }
        Command::OutputEngage { screen, output } | Command::OutputDisengage { screen, output } => {
            let ids: Vec<OutputId> = match (output, screen) {
                (Some(output), _) => {
                    if !outputs.bindings.iter().any(|b| b.id == *output) {
                        return Err(not_found(output));
                    }
                    vec![*output]
                }
                (None, Some(screen)) => {
                    let screen = resolve_screen(project, screen)?;
                    outputs.of(screen).map(|b| b.id).collect()
                }
                (None, None) => outputs
                    .bindings
                    .iter()
                    .filter(|b| project.screen(b.screen).is_some())
                    .map(|b| b.id)
                    .collect(),
            };
            let engage = matches!(command, Command::OutputEngage { .. });
            for id in ids {
                if engage {
                    live.engaged.insert(id);
                } else {
                    live.engaged.remove(&id);
                }
            }
            Ok((Reply::default(), false))
        }
        _ => Err(CommandError::Invalid {
            message: format!("{} is not an output command", command.name()),
        }),
    }
}

fn not_found(output: &OutputId) -> CommandError {
    CommandError::NotFound {
        kind: "output".into(),
        reference: output.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apply::apply;

    #[test]
    fn ndi_outputs_follow_the_screen_name() {
        let default: OutputTarget = serde_json::from_str(r#"{"type":"ndi"}"#).expect("ndi");
        assert_eq!(default.ndi_name("Main").as_deref(), Some("ProBS – Main"));
        let own = OutputTarget::Ndi {
            name: " Livestream ".into(),
        };
        assert_eq!(own.ndi_name("Main").as_deref(), Some("Livestream"));
        let display = OutputTarget::Display {
            uuid: "u".into(),
            name: "TV".into(),
        };
        assert_eq!(display.ndi_name("Main"), None);
    }

    fn run(project: &mut Project, live: &mut LiveState, json: &str) {
        let command: Command = serde_json::from_str(json).expect("command");
        apply(project, live, &command).expect("applies");
    }

    fn output(
        outputs: &mut Outputs,
        project: &Project,
        live: &mut LiveState,
        json: &str,
    ) -> Result<Option<String>, CommandError> {
        let command: Command = serde_json::from_str(json).expect("command");
        apply_output(outputs, project, live, &command).map(|(reply, _)| reply.created)
    }

    #[test]
    fn a_decklink_connector_is_one_output_whose_mode_can_change() {
        let (mut project, mut live, mut outputs) =
            (Project::default(), LiveState::default(), Outputs::default());
        for name in ["Wall", "Stage"] {
            let json = format!(r#"{{"type":"screen.create","name":"{name}"}}"#);
            run(&mut project, &mut live, &json);
        }
        let add = |screen: &str| {
            format!(
                r#"{{"type":"output.add","screen":"{screen}","target":{{"type":"decklink","device":"1234ABCD-0","name":"DeckLink 8K Pro (1)"}}}}"#
            )
        };
        let id = output(&mut outputs, &project, &mut live, &add("Wall"))
            .expect("added")
            .expect("an id");
        assert!(
            output(&mut outputs, &project, &mut live, &add("Stage")).is_err(),
            "one connector plays one screen"
        );
        let update = |target: &str| {
            format!(r#"{{"type":"output.update","output":"{id}","target":{target}}}"#)
        };
        let mode = r#"{"type":"decklink","device":"1234ABCD-0","name":"DeckLink 8K Pro (1)","mode":"4k50"}"#;
        output(&mut outputs, &project, &mut live, &update(mode)).expect("a mode");
        assert!(matches!(
            &outputs.bindings[0].target,
            OutputTarget::DeckLink { mode, .. } if mode == "4k50"
        ));
        assert!(
            output(
                &mut outputs,
                &project,
                &mut live,
                &update(r#"{"type":"ndi"}"#)
            )
            .is_err(),
            "an output keeps its kind"
        );
        // The screen's mode is the default, and isn't written out.
        let json = serde_json::to_string(&OutputTarget::DeckLink {
            device: "d".into(),
            name: "n".into(),
            mode: String::new(),
            placement: DeckLinkPlacement::Fit,
        })
        .expect("json");
        assert_eq!(json, r#"{"type":"decklink","device":"d","name":"n"}"#);
        // FB-43: top left, 1:1, changed like the mode.
        let top_left = r#"{"type":"decklink","device":"1234ABCD-0","name":"DeckLink 8K Pro (1)","placement":"top_left"}"#;
        output(&mut outputs, &project, &mut live, &update(top_left)).expect("a placement");
        assert!(matches!(
            &outputs.bindings[0].target,
            OutputTarget::DeckLink { placement: DeckLinkPlacement::TopLeft, mode, .. } if mode.is_empty()
        ));
    }

    #[test]
    fn outputs_are_added_engaged_and_removed() {
        let (mut project, mut live, mut outputs) =
            (Project::default(), LiveState::default(), Outputs::default());
        run(
            &mut project,
            &mut live,
            r#"{"type":"screen.create","name":"Wall"}"#,
        );
        run(
            &mut project,
            &mut live,
            r#"{"type":"screen.create","name":"Stage"}"#,
        );
        let display = |uuid: &str| {
            format!(
                r#"{{"type":"output.add","screen":"Wall","target":{{"type":"display","uuid":"{uuid}","name":"Projector"}}}}"#
            )
        };
        let left = output(&mut outputs, &project, &mut live, &display("A")).expect("added");
        output(&mut outputs, &project, &mut live, &display("B")).expect("a second output");
        assert!(
            output(&mut outputs, &project, &mut live, &display("A")).is_err(),
            "the same display twice"
        );
        assert!(!outputs.any_engaged(&project, &live));

        output(
            &mut outputs,
            &project,
            &mut live,
            r#"{"type":"output.engage","screen":"Wall"}"#,
        )
        .expect("engage");
        assert_eq!(live.engaged.len(), 2);
        assert!(outputs.any_engaged(&project, &live));
        let left = left.expect("an id");
        output(
            &mut outputs,
            &project,
            &mut live,
            &format!(r#"{{"type":"output.disengage","output":"{left}"}}"#),
        )
        .expect("disengage one");
        assert_eq!(live.engaged.len(), 1);
        output(
            &mut outputs,
            &project,
            &mut live,
            r#"{"type":"output.disengage"}"#,
        )
        .expect("disengage all");
        assert!(live.engaged.is_empty());
        output(
            &mut outputs,
            &project,
            &mut live,
            &format!(r#"{{"type":"output.remove","output":"{left}"}}"#),
        )
        .expect("remove");
        assert_eq!(outputs.bindings.len(), 1);

        let path = std::env::temp_dir().join(format!("probs-outputs-{}.json", std::process::id()));
        outputs.save(&path).expect("save");
        assert_eq!(Outputs::load(&path), outputs);
        let _ = std::fs::remove_file(&path);
    }
}
