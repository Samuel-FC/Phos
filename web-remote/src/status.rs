//! What ProBS reports on `GET /api/v1/status` and in `{"event": "status"}`
//! (`probs_core::status::Status`). A copy, so the remote does not compile the
//! engine to WebAssembly; every field has a default, so an older or newer
//! ProBS still shows what both know.

use serde::Deserialize;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Status {
    pub revision: u64,
    pub screens: Vec<Screen>,
    pub scenes: Vec<Scene>,
    pub sections: Vec<Section>,
    pub lyrics: Lyrics,
    pub bible: Bible,
    pub timers: Vec<Timer>,
    pub messages: Vec<Message>,
    pub message: Option<String>,
    pub outputs_engaged: bool,
    /// What next/previous step through: "lyrics" or "bible".
    pub presenting: String,
    /// The themes, the default one first (FB-20).
    pub themes: Vec<Theme>,
    /// The theme on air.
    pub theme: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Deserialize)]
#[serde(default)]
pub struct Theme {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Screen {
    pub id: String,
    pub name: String,
    pub program: Option<String>,
    pub preview: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Scene {
    pub id: String,
    pub name: String,
    /// `#rrggbb` or `#rrggbbaa`.
    pub color: Option<String>,
    pub section: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Section {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Slide {
    pub label: String,
    pub text: String,
    /// A song section's colour (`#rrggbb`), as in the Mac's slide grid.
    pub color: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Song {
    pub id: String,
    pub title: String,
}

/// A playlist entry: a song or a passage.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub title: String,
    /// A passage's own translation, when it has one.
    pub translation: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Lyrics {
    /// The project's song playlist (FB-13) and the entry selected.
    pub playlist: Vec<Entry>,
    pub entry: Option<String>,
    pub song: Option<Song>,
    pub slides: Vec<Slide>,
    pub position: Option<usize>,
    pub on_air: bool,
    pub current: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Bible {
    /// The project's Bible playlist (FB-13) and the entry selected.
    pub playlist: Vec<Entry>,
    pub entry: Option<String>,
    pub passage: Option<String>,
    pub translation: Option<String>,
    pub slides: Vec<Slide>,
    pub position: Option<usize>,
    pub on_air: bool,
    pub current: Option<String>,
    pub reference: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Timer {
    pub id: String,
    pub name: String,
    pub text: String,
    pub running: bool,
    pub ended: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Message {
    pub id: String,
    pub name: String,
    pub text: String,
    pub on_air: bool,
}

/// Where a scene is: on air somewhere, cued somewhere, or neither.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneState {
    Live,
    Cued,
    Idle,
}

impl Status {
    pub fn scene_state(&self, scene: &str) -> SceneState {
        let on = |slot: &Option<String>| slot.as_deref() == Some(scene);
        if self.screens.iter().any(|s| on(&s.program)) {
            SceneState::Live
        } else if self.screens.iter().any(|s| on(&s.preview)) {
            SceneState::Cued
        } else {
            SceneState::Idle
        }
    }

    /// Scenes in list order, in runs that share a section: `(section name, scenes)`.
    pub fn scene_groups(&self) -> Vec<(Option<String>, Vec<Scene>)> {
        let mut groups: Vec<(Option<String>, Vec<Scene>)> = Vec::new();
        let mut current: Option<&Option<String>> = None;
        for scene in &self.scenes {
            if current != Some(&scene.section) {
                let name = scene.section.as_ref().map(|id| {
                    self.sections
                        .iter()
                        .find(|s| &s.id == id)
                        .map_or_else(String::new, |s| s.name.clone())
                });
                groups.push((name, Vec::new()));
                current = Some(&scene.section);
            }
            if let Some((_, scenes)) = groups.last_mut() {
                scenes.push(scene.clone());
            }
        }
        groups
    }
}

/// "3 / 12", or empty without a position.
pub fn position(at: Option<usize>, count: usize) -> String {
    match at {
        Some(at) if count > 0 => format!("{} / {count}", at + 1),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_status_and_groups_scenes() {
        let status: Status = serde_json::from_str(
            r##"{
                "revision": 3, "presenting": "lyrics", "unknown": 1,
                "screens": [{"id": "s1", "name": "Wall", "program": "a", "preview": "b", "linked": true, "mode": "studio", "panic": null}],
                "scenes": [
                    {"id": "a", "name": "Welcome", "color": "#c62a2f", "section": null},
                    {"id": "b", "name": "Song", "section": "x"},
                    {"id": "c", "name": "Prayer", "section": "x"}
                ],
                "sections": [{"id": "x", "name": "Worship", "color": null, "collapsed": false}],
                "lyrics": {"slides": [{"label": "V1", "text": "one", "color": "#3b82f6"}], "position": 0, "on_air": true,
                    "playlist": [{"id": "e1", "title": "Opening"}, {"id": "e2", "title": "Closing"}], "entry": "e2"}
            }"##,
        )
        .unwrap_or_default();
        assert_eq!(status.revision, 3);
        assert_eq!(status.scene_state("a"), SceneState::Live);
        assert_eq!(status.scene_state("b"), SceneState::Cued);
        assert_eq!(status.scene_state("c"), SceneState::Idle);
        let groups = status.scene_groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, None);
        assert_eq!(groups[1].0.as_deref(), Some("Worship"));
        assert_eq!(groups[1].1.len(), 2);
        assert_eq!(
            position(status.lyrics.position, status.lyrics.slides.len()),
            "1 / 1"
        );
        assert_eq!(position(None, 4), "");
        assert_eq!(status.lyrics.playlist[1].title, "Closing");
        assert_eq!(status.lyrics.entry.as_deref(), Some("e2"));
        assert_eq!(status.lyrics.slides[0].color.as_deref(), Some("#3b82f6"));
        assert_eq!(status.presenting, "lyrics");
    }
}
