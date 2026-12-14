//! Physical outputs (M2-07, M2-15): which displays (later DeckLink ports and
//! NDI senders) show each screen.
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
}

impl OutputTarget {
    pub fn name(&self) -> &str {
        match self {
            Self::Display { name, .. } | Self::AudioDevice { name, .. } => name,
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
            let id = OutputId::new();
            outputs.bindings.push(OutputBinding {
                id,
                screen,
                target: target.clone(),
            });
            Ok((
                Reply {
                    created: Some(id.to_string()),
                },
                true,
            ))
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
