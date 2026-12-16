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
    /// The slideshows, by name (FB-10).
    pub slideshows: Vec<Slideshow>,
    /// This Mac's livestreams (L-03).
    pub streams: Vec<Stream>,
}

/// A livestream: whether it runs and how it is doing.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Stream {
    pub id: String,
    pub name: String,
    pub streaming: bool,
    pub report: Option<StreamReport>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StreamReport {
    /// "connecting", "live" or "reconnecting".
    pub state: String,
    pub error: String,
}

impl Stream {
    /// "Live", "Connecting…", "Reconnecting…" or "Off", and the CSS class
    /// of its light (FB-47): green, orange, red or grey, as on the Mac.
    pub fn state(&self) -> (&'static str, &'static str) {
        if !self.streaming {
            return ("Off", "off");
        }
        match self.report.as_ref().map(|r| r.state.as_str()) {
            Some("live") => ("Live", "live"),
            Some("reconnecting") => ("Reconnecting…", "down"),
            _ => ("Connecting…", "trying"),
        }
    }
}

/// A slideshow: its slides by name, the one shown, whether it plays.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Slideshow {
    pub id: String,
    pub name: String,
    pub slides: Vec<SlideName>,
    /// The slide shown (in `slides`).
    pub slide: Option<usize>,
    pub playing: bool,
    pub on_air: bool,
    /// Its place among the slideshows used in scenes (FB-47); `None`: in
    /// no scene.
    pub order: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct SlideName {
    pub id: String,
    pub name: String,
    /// Changes with the slide, so its thumbnail is fetched again.
    pub rev: String,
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
    /// "studio" or "direct" (the screen's own, else the project's).
    pub mode: String,
}

impl Screen {
    /// Studio mode: it has a preview to take. A Mac too old to say counts
    /// as Studio.
    pub fn studio(&self) -> bool {
        self.mode != "direct"
    }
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
    /// The slideshows used in scenes, in scene, screen and layer order
    /// (FB-47).
    pub fn slideshows_in_scenes(&self) -> Vec<Slideshow> {
        let mut shows: Vec<Slideshow> = self
            .slideshows
            .iter()
            .filter(|s| s.order.is_some())
            .cloned()
            .collect();
        shows.sort_by_key(|s| s.order);
        shows
    }

    pub fn scene_state(&self, scene: &str) -> SceneState {
        let on = |slot: &Option<String>| slot.as_deref() == Some(scene);
        if self.screens.iter().any(|s| on(&s.program)) {
            SceneState::Live
        } else if self.screens.iter().any(|s| s.studio() && on(&s.preview)) {
            SceneState::Cued
        } else {
            SceneState::Idle
        }
    }

    /// Some screen is in Studio mode, so Transition All does something
    /// (FB-37).
    pub fn studio(&self) -> bool {
        self.screens.iter().any(Screen::studio)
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
                    "playlist": [{"id": "e1", "title": "Opening"}, {"id": "e2", "title": "Closing"}], "entry": "e2"},
                "slideshows": [{"id": "p", "name": "Announcements", "slides": [{"id": "s", "name": "Welcome", "rev": "1f"}],
                    "slide": 0, "playing": true, "on_air": false, "order": 1},
                    {"id": "q", "name": "Kids", "slides": [], "slide": null, "playing": true, "on_air": true, "order": 0},
                    {"id": "r", "name": "Unused", "slides": [], "slide": null, "playing": true, "on_air": false, "order": null}],
                "streams": [{"id": "o", "name": "YouTube", "screen": "s1", "streaming": true,
                    "report": {"state": "live", "since_ms": 5000}}]
            }"##,
        )
        .unwrap_or_default();
        assert_eq!(status.revision, 3);
        assert_eq!(status.slideshows[0].slides[0].name, "Welcome");
        assert_eq!(status.slideshows[0].slide, Some(0));
        assert_eq!(status.slideshows[0].slides[0].rev, "1f");
        // FB-47: only those in scenes, in their order.
        let names: Vec<String> = status
            .slideshows_in_scenes()
            .into_iter()
            .map(|s| s.name)
            .collect();
        assert_eq!(names, ["Kids", "Announcements"]);
        assert_eq!(status.streams[0].state(), ("Live", "live"));
        let mut stopped = status.streams[0].clone();
        stopped.streaming = false;
        assert_eq!(stopped.state().1, "off");
        assert_eq!(status.scene_state("a"), SceneState::Live);
        assert_eq!(status.scene_state("b"), SceneState::Cued);
        assert_eq!(status.scene_state("c"), SceneState::Idle);
        let groups = status.scene_groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].0, None);
        assert_eq!(groups[1].0.as_deref(), Some("Worship"));
        assert_eq!(groups[1].1.len(), 2);
        assert!(status.studio());
        // FB-37: in Direct mode no PREVIEW and no Transition All.
        let mut direct = status.clone();
        direct.screens[0].mode = "direct".into();
        assert_eq!(direct.scene_state("b"), SceneState::Idle);
        assert!(!direct.studio());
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
