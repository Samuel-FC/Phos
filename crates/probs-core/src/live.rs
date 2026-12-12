//! Live state: what each screen shows. Kept apart from the [`crate::model::Project`]
//! because it is not part of the document: taking a scene is not undoable and
//! does not make the project "edited".

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::clock;
use crate::ids::{OutputId, SceneId, ScreenId};
use crate::model::{Project, TransitionKind, TransitionSpec};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LiveState {
    pub screens: BTreeMap<ScreenId, ScreenLive>,
    /// The outputs showing their screen right now (see [`crate::outputs`]).
    #[serde(default)]
    pub engaged: BTreeSet<OutputId>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScreenLive {
    /// On air.
    pub program: Option<SceneId>,
    /// Cued (Studio mode).
    pub preview: Option<SceneId>,
    /// The transition to `program`, while it runs (and a little after).
    #[serde(default)]
    pub transition: Option<Transition>,
    /// A panic button is active: black or the logo is shown instead of
    /// `program` until a scene is taken or the screen is restored.
    #[serde(default)]
    pub panic: Option<Panic>,
}

/// A transition from one scene to the current program.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Transition {
    /// What was on air before (`None`: black).
    pub from: Option<SceneId>,
    pub spec: TransitionSpec,
    /// [`clock::now_ms`] when it started.
    pub started_ms: u64,
}

impl Transition {
    /// How far along it is at `now_ms`, from 0 to 1.
    pub fn progress(&self, now_ms: u64) -> f32 {
        if self.spec.kind == TransitionKind::Cut || self.spec.duration_ms == 0 {
            return 1.0;
        }
        let elapsed = now_ms.saturating_sub(self.started_ms) as f32;
        (elapsed / self.spec.duration_ms as f32).clamp(0.0, 1.0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Panic {
    Black,
    Logo,
}

impl ScreenLive {
    /// Puts `scene` on air with a transition, and ends any panic.
    pub fn go_live(&mut self, scene: Option<SceneId>, spec: TransitionSpec) {
        if self.program == scene && self.panic.is_none() {
            return;
        }
        let from = if self.panic.is_some() {
            None
        } else {
            self.program
        };
        self.transition = Some(Transition {
            from,
            spec,
            started_ms: clock::now_ms(),
        });
        self.program = scene;
        self.panic = None;
    }
}

impl LiveState {
    pub fn screen(&self, id: ScreenId) -> ScreenLive {
        self.screens.get(&id).copied().unwrap_or_default()
    }

    /// Drops what no longer exists after a document change or undo: removed
    /// screens, and scenes that were deleted.
    pub fn retain_valid(&mut self, project: &Project) {
        self.screens.retain(|id, _| project.screen(*id).is_some());
        for live in self.screens.values_mut() {
            for slot in [&mut live.program, &mut live.preview] {
                if slot.is_some_and(|s| project.scene(s).is_none()) {
                    *slot = None;
                }
            }
        }
    }
}
