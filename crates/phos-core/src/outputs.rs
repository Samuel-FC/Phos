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
    /// An NDI sender on the network (M7-04). Empty `name`: "Phos – <screen>",
    /// following the screen's name.
    Ndi {
        #[serde(default)]
        name: String,
        /// Added while the app was called ProBS, without a name of its own:
        /// it keeps going by "ProBS – <screen>", so receivers that pick the
        /// source by name still find it (FB-59).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        legacy_name: bool,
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
    /// A livestream (L-03): the screen and its sound to an RTMP(S) server
    /// such as YouTube. It runs from `stream.start` to `stream.stop`, apart
    /// from engaging, so turning the projectors off never ends it. The
    /// stream key is kept in the Mac's Keychain, never here.
    Stream {
        /// Shown on its row ("YouTube").
        #[serde(default)]
        name: String,
        /// The server without the key: `rtmps://a.rtmps.youtube.com:443/live2`.
        server: String,
        #[serde(default = "stream_width")]
        width: u32,
        #[serde(default = "stream_height")]
        height: u32,
        #[serde(default = "stream_video_kbps")]
        video_kbps: u32,
        #[serde(default = "stream_audio_kbps")]
        audio_kbps: u32,
    },
}

fn stream_width() -> u32 {
    1920
}

fn stream_height() -> u32 {
    1080
}

fn stream_video_kbps() -> u32 {
    6000
}

fn stream_audio_kbps() -> u32 {
    160
}

/// YouTube's server for RTMPS, which a new Stream output starts with.
pub const YOUTUBE_RTMPS: &str = "rtmps://a.rtmps.youtube.com:443/live2";

/// How a livestream is doing, as the app reports it (`stream.report`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StreamReport {
    pub state: StreamPhase,
    /// Since when (shared clock ms): live since, or trying since.
    pub since_ms: u64,
    /// Why it is reconnecting.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StreamPhase {
    Connecting,
    Live,
    Reconnecting,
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
            Self::Ndi { name, .. } if name.is_empty() => "NDI",
            Self::Ndi { name, .. } => name,
            Self::Stream { name, .. } if name.trim().is_empty() => "Stream",
            Self::Stream { name, .. } => name,
        }
    }

    /// The name an NDI sender of this screen goes by.
    pub fn ndi_name(&self, screen: &str) -> Option<String> {
        match self {
            Self::Ndi { name, legacy_name } if name.trim().is_empty() => {
                let app = if *legacy_name { "ProBS" } else { "Phos" };
                Some(format!("{app} – {screen}"))
            }
            Self::Ndi { name, .. } => Some(name.trim().to_owned()),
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

    /// For outputs carried over from ProBS (FB-59): NDI outputs without a
    /// name of their own keep their "ProBS – <screen>" name. Whether any did.
    pub fn keep_probs_ndi_names(&mut self) -> bool {
        let mut changed = false;
        for binding in &mut self.bindings {
            if let OutputTarget::Ndi { name, legacy_name } = &mut binding.target
                && name.trim().is_empty()
                && !*legacy_name
            {
                *legacy_name = true;
                changed = true;
            }
        }
        changed
    }

    /// The outputs of a screen.
    pub fn of(&self, screen: ScreenId) -> impl Iterator<Item = &OutputBinding> {
        self.bindings.iter().filter(move |b| b.screen == screen)
    }

    /// Whether anything is on air through an output of this project (a
    /// livestream counts: no update installs while one runs).
    pub fn any_engaged(&self, project: &Project, live: &LiveState) -> bool {
        self.bindings.iter().any(|b| {
            (live.engaged.contains(&b.id) || live.streaming.contains(&b.id))
                && project.screen(b.screen).is_some()
        })
    }

    /// Whether a livestream runs.
    pub fn any_streaming(&self, project: &Project, live: &LiveState) -> bool {
        self.bindings
            .iter()
            .any(|b| live.streaming.contains(&b.id) && project.screen(b.screen).is_some())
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
            live.streaming.remove(output);
            live.stream_states.remove(output);
            Ok((Reply::default(), true))
        }
        Command::OutputEngage { screen, output } | Command::OutputDisengage { screen, output } => {
            // Livestreams start and stop on their own (L-03).
            let ids = pick(outputs, project, screen.as_ref(), output.as_ref(), false)?;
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
        Command::StreamStart { screen, output } | Command::StreamStop { screen, output } => {
            let ids = pick(outputs, project, screen.as_ref(), output.as_ref(), true)?;
            let start = matches!(command, Command::StreamStart { .. });
            for id in ids {
                if start {
                    live.streaming.insert(id);
                } else {
                    live.streaming.remove(&id);
                    live.stream_states.remove(&id);
                }
            }
            Ok((Reply::default(), false))
        }
        Command::StreamReport { output, report } => {
            if live.streaming.contains(output) {
                match report {
                    Some(report) => live.stream_states.insert(*output, report.clone()),
                    None => live.stream_states.remove(output),
                };
            }
            Ok((Reply::default(), false))
        }
        _ => Err(CommandError::Invalid {
            message: format!("{} is not an output command", command.name()),
        }),
    }
}

/// The outputs a command names: one `output`, the outputs of a `screen`, or
/// all of them; only livestreams (`streams`) or only the others.
fn pick(
    outputs: &Outputs,
    project: &Project,
    screen: Option<&crate::command::Ref>,
    output: Option<&OutputId>,
    streams: bool,
) -> Result<Vec<OutputId>, CommandError> {
    let is_stream = |b: &OutputBinding| matches!(b.target, OutputTarget::Stream { .. });
    if let Some(output) = output {
        let binding = outputs
            .bindings
            .iter()
            .find(|b| b.id == *output)
            .ok_or_else(|| not_found(output))?;
        return match (is_stream(binding), streams) {
            (true, false) => Err(CommandError::invalid(
                "a livestream starts and stops with stream.start and stream.stop",
            )),
            (false, true) => Err(CommandError::invalid("that output is not a livestream")),
            _ => Ok(vec![*output]),
        };
    }
    let screen = screen.map(|s| resolve_screen(project, s)).transpose()?;
    Ok(outputs
        .bindings
        .iter()
        .filter(|b| screen.is_none_or(|s| b.screen == s))
        .filter(|b| project.screen(b.screen).is_some() && is_stream(b) == streams)
        .map(|b| b.id)
        .collect())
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
        assert_eq!(default.ndi_name("Main").as_deref(), Some("Phos – Main"));
        let own = OutputTarget::Ndi {
            name: " Livestream ".into(),
            legacy_name: false,
        };
        assert_eq!(own.ndi_name("Main").as_deref(), Some("Livestream"));
        let from_probs: OutputTarget =
            serde_json::from_str(r#"{"type":"ndi","legacy_name":true}"#).expect("ndi");
        assert_eq!(from_probs.ndi_name("Main").as_deref(), Some("ProBS – Main"));
        let display = OutputTarget::Display {
            uuid: "u".into(),
            name: "TV".into(),
        };
        assert_eq!(display.ndi_name("Main"), None);
    }

    #[test]
    fn unnamed_ndi_outputs_from_probs_keep_their_name() {
        let mut outputs: Outputs = serde_json::from_str(
            r#"{"bindings":[
                {"id":"00000000-0000-0000-0000-000000000001","screen":"00000000-0000-0000-0000-000000000002","target":{"type":"ndi","name":""}},
                {"id":"00000000-0000-0000-0000-000000000003","screen":"00000000-0000-0000-0000-000000000002","target":{"type":"ndi","name":"Stage"}},
                {"id":"00000000-0000-0000-0000-000000000004","screen":"00000000-0000-0000-0000-000000000002","target":{"type":"display","uuid":"u","name":"TV"}}
            ]}"#,
        )
        .expect("outputs");
        assert!(outputs.keep_probs_ndi_names());
        let names: Vec<_> = outputs
            .bindings
            .iter()
            .map(|b| b.target.ndi_name("Main"))
            .collect();
        assert_eq!(
            names,
            [Some("ProBS – Main".into()), Some("Stage".into()), None]
        );
        assert!(!outputs.keep_probs_ndi_names(), "only once");
        let json = serde_json::to_string(&outputs).expect("json");
        assert_eq!(json.matches("legacy_name").count(), 1);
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

    /// L-03: a livestream starts and stops on its own, apart from engaging,
    /// and counts as on air (no update installs).
    #[test]
    fn livestreams_start_and_stop_apart_from_engaging() {
        let (mut project, mut live, mut outputs) =
            (Project::default(), LiveState::default(), Outputs::default());
        run(
            &mut project,
            &mut live,
            r#"{"type":"screen.create","name":"Stream"}"#,
        );
        let add = |target: &str| {
            format!(r#"{{"type":"output.add","screen":"Stream","target":{target}}}"#)
        };
        let stream: OutputId = output(
            &mut outputs,
            &project,
            &mut live,
            &add(r#"{"type":"stream","name":"YouTube","server":"rtmps://a.rtmps.youtube.com:443/live2"}"#),
        )
        .expect("a stream")
        .expect("its id")
        .parse()
        .expect("an id");
        let ndi: OutputId = output(&mut outputs, &project, &mut live, &add(r#"{"type":"ndi"}"#))
            .expect("NDI")
            .expect("its id")
            .parse()
            .expect("an id");
        assert!(matches!(
            &outputs.bindings[0].target,
            OutputTarget::Stream {
                width: 1920,
                height: 1080,
                video_kbps: 6000,
                audio_kbps: 160,
                ..
            }
        ));
        // Engaging everything leaves the stream alone…
        output(
            &mut outputs,
            &project,
            &mut live,
            r#"{"type":"output.engage"}"#,
        )
        .expect("engage");
        assert!(live.engaged.contains(&ndi) && !live.engaged.contains(&stream));
        assert!(!outputs.any_streaming(&project, &live));
        let engage_stream = format!(r#"{{"type":"output.engage","output":"{stream}"}}"#);
        assert!(output(&mut outputs, &project, &mut live, &engage_stream).is_err());
        // …the stream starts on its own, and stays when outputs go off.
        output(
            &mut outputs,
            &project,
            &mut live,
            r#"{"type":"stream.start","screen":"Stream"}"#,
        )
        .expect("start");
        assert!(live.streaming.contains(&stream) && !live.streaming.contains(&ndi));
        output(
            &mut outputs,
            &project,
            &mut live,
            r#"{"type":"output.disengage"}"#,
        )
        .expect("disengage");
        assert!(live.streaming.contains(&stream));
        assert!(
            outputs.any_engaged(&project, &live),
            "a stream counts as on air"
        );
        // The app reports how it is doing; the status shows it.
        let report = format!(
            r#"{{"type":"stream.report","output":"{stream}","report":{{"state":"live","since_ms":5000}}}}"#
        );
        output(&mut outputs, &project, &mut live, &report).expect("report");
        let snapshot = crate::engine::Snapshot {
            project: project.clone(),
            live: live.clone(),
            outputs: outputs.clone(),
            ..crate::engine::Snapshot::default()
        };
        let status = crate::status::status(&snapshot, 6000, 0);
        assert_eq!(status.streams.len(), 1);
        assert_eq!(status.streams[0].name, "YouTube");
        assert!(status.streams[0].streaming);
        assert_eq!(
            status.streams[0]
                .report
                .as_ref()
                .map(|r| (r.state, r.since_ms)),
            Some((StreamPhase::Live, 5000))
        );
        // Stopping forgets the report.
        let stop = format!(r#"{{"type":"stream.stop","output":"{stream}"}}"#);
        output(&mut outputs, &project, &mut live, &stop).expect("stop");
        assert!(live.streaming.is_empty() && live.stream_states.is_empty());
        output(&mut outputs, &project, &mut live, &report).expect("a late report");
        assert!(
            live.stream_states.is_empty(),
            "a stopped stream ignores late reports"
        );
        assert!(
            output(
                &mut outputs,
                &project,
                &mut live,
                &format!(r#"{{"type":"stream.start","output":"{ndi}"}}"#)
            )
            .is_err(),
            "NDI is not a stream"
        );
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

        let path = std::env::temp_dir().join(format!("phos-outputs-{}.json", std::process::id()));
        outputs.save(&path).expect("save");
        assert_eq!(Outputs::load(&path), outputs);
        let _ = std::fs::remove_file(&path);
    }
}
