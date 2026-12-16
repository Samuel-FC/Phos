//! Slideshows (FB-10): slides one after the other, each a small scene of
//! its own, every image of a folder (live) or a list of images. A slideshow
//! is one element placed in scenes; one playhead per slideshow
//! ([`crate::live::SlideshowLive`]) shows the same slide everywhere.
//!
//! Projects from before FB-10 stored `folder`, `files`, `interval_ms` and
//! `fade_ms`; they are read into a folder or images slide ([`SlideshowFile`]).

use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::SlideId;
use crate::live::{SlideFacts, SlideStep};
use crate::model::{SceneItem, Size, TransitionKind, TransitionSpec};
use crate::props::Rgba;

/// Slides are designed at this size unless the slideshow says otherwise.
pub const DEFAULT_SIZE: Size = Size {
    width: 1920,
    height: 1080,
};
/// How long a slide shows unless the slideshow says otherwise.
pub const DEFAULT_INTERVAL_MS: u32 = 5000;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(from = "SlideshowFile")]
pub struct Slideshow {
    pub slides: Vec<Slide>,
    /// The size slides are designed at; each layer fits them into its box.
    pub size: Size,
    /// How long a slide shows unless it has its own time.
    pub interval_ms: u32,
    /// How slides change unless one has its own transition.
    pub transition: TransitionSpec,
}

/// One slide.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Slide {
    pub id: SlideId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub content: SlideContent,
    #[serde(default)]
    pub time: SlideTime,
    /// How this slide comes in; `None`: the slideshow's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<TransitionSpec>,
}

/// What a slide shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SlideContent {
    /// Its own layers, like a scene, at the slideshow's size.
    Designed {
        #[serde(default)]
        items: Vec<SceneItem>,
    },
    /// One slide per image in the folder, in name order; images added or
    /// removed there join or leave by themselves.
    Folder { folder: PathBuf },
    /// One slide per image.
    Images { files: Vec<PathBuf> },
}

/// How long a slide shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SlideTime {
    /// The slideshow's interval.
    #[default]
    Show,
    /// Its own time.
    Ms(u32),
    /// Until its video has played to its cut-off point.
    UntilVideoEnds,
}

impl Slide {
    pub fn new(content: SlideContent) -> Self {
        Self {
            id: SlideId::new(),
            name: None,
            content,
            time: SlideTime::Show,
            transition: None,
        }
    }

    /// Its name as lists show it: its own, else its folder's, its one
    /// image's, or "Slide n" (`index` counted from 0).
    pub fn label(&self, index: usize) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        let file = |path: &Path| {
            path.file_name().map_or_else(
                || path.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            )
        };
        match &self.content {
            SlideContent::Folder { folder } => file(folder),
            SlideContent::Images { files } if files.len() == 1 => file(&files[0]),
            _ => format!("Slide {}", index + 1),
        }
    }

    /// The slide's layers (designed slides only).
    pub fn items(&self) -> &[SceneItem] {
        match &self.content {
            SlideContent::Designed { items } => items,
            _ => &[],
        }
    }
}

impl Slideshow {
    /// A slideshow of `slides` with the default size, interval and fade.
    pub fn new(slides: Vec<Slide>) -> Self {
        Self {
            slides,
            size: DEFAULT_SIZE,
            interval_ms: DEFAULT_INTERVAL_MS,
            transition: default_transition(),
        }
    }

    /// Every image of `folder`.
    pub fn of_folder(folder: PathBuf) -> Self {
        Self::new(vec![Slide::new(SlideContent::Folder { folder })])
    }

    /// These images.
    pub fn of_images(files: Vec<PathBuf>) -> Self {
        Self::new(vec![Slide::new(SlideContent::Images { files })])
    }

    /// The slides in the order they show: a designed slide once, a folder
    /// or images slide once per image (a folder's count from `facts`), each
    /// with its time and transition.
    pub fn timeline(&self, facts: Option<&SlideFacts>) -> Vec<SlideStep> {
        let mut steps = Vec::new();
        for (index, slide) in self.slides.iter().enumerate() {
            let images = match &slide.content {
                SlideContent::Designed { .. } => 1,
                SlideContent::Folder { .. } => facts
                    .and_then(|f| f.images.get(&slide.id))
                    .copied()
                    .unwrap_or(0),
                SlideContent::Images { files } => files.len(),
            };
            let video_ms = facts.and_then(|f| f.video_ms.get(&slide.id)).copied();
            let transition = self.transition_of(slide);
            let fade_ms = match transition.kind {
                TransitionKind::Cut => 0,
                _ => u64::from(transition.duration_ms),
            };
            for image in 0..images {
                steps.push(SlideStep {
                    slide: index,
                    image,
                    time_ms: self.time_of(slide, video_ms),
                    fade_ms,
                });
            }
        }
        steps
    }

    /// The step (in [`Slideshow::timeline`]) where slide `index` starts:
    /// what `slideshow.go_to` takes to show it. `None` when it shows
    /// nothing now (an empty folder).
    pub fn first_step(&self, index: usize, facts: Option<&SlideFacts>) -> Option<usize> {
        self.timeline(facts).iter().position(|s| s.slide == index)
    }

    /// The folders its slides show.
    pub fn folders(&self) -> impl Iterator<Item = &Path> {
        self.slides.iter().filter_map(|s| match &s.content {
            SlideContent::Folder { folder } => Some(folder.as_path()),
            _ => None,
        })
    }

    /// How long `slide` shows, in milliseconds. Until-its-video-ends uses
    /// `video_ms` when known, else the interval.
    pub fn time_of(&self, slide: &Slide, video_ms: Option<u64>) -> u64 {
        match slide.time {
            SlideTime::Show => u64::from(self.interval_ms),
            SlideTime::Ms(ms) => u64::from(ms),
            SlideTime::UntilVideoEnds => video_ms.unwrap_or(u64::from(self.interval_ms)),
        }
    }

    /// How `slide` comes in.
    pub fn transition_of(&self, slide: &Slide) -> TransitionSpec {
        slide.transition.unwrap_or(self.transition)
    }

    /// The slide called `name` (its label, case and spaces aside) or with
    /// that id: its index.
    pub fn find(&self, name: &str) -> Option<usize> {
        let wanted = name.trim().to_lowercase();
        self.slides.iter().enumerate().position(|(i, slide)| {
            slide.id.to_string() == name.trim() || slide.label(i).trim().to_lowercase() == wanted
        })
    }

    pub fn slide(&self, id: SlideId) -> Option<&Slide> {
        self.slides.iter().find(|s| s.id == id)
    }

    pub fn slide_mut(&mut self, id: SlideId) -> Option<&mut Slide> {
        self.slides.iter_mut().find(|s| s.id == id)
    }
}

fn default_transition() -> TransitionSpec {
    TransitionSpec {
        kind: TransitionKind::Fade,
        duration_ms: 1000,
        color: Rgba::BLACK,
    }
}

fn default_size() -> Size {
    DEFAULT_SIZE
}

fn default_interval() -> u32 {
    DEFAULT_INTERVAL_MS
}

/// A slideshow as stored, today's shape or the one before FB-10.
#[derive(Deserialize, JsonSchema)]
struct SlideshowFile {
    #[serde(default)]
    slides: Vec<Slide>,
    #[serde(default = "default_size")]
    size: Size,
    #[serde(default = "default_interval")]
    interval_ms: u32,
    #[serde(default)]
    transition: Option<TransitionSpec>,
    /// Before FB-10: every image of this folder.
    #[serde(default)]
    folder: Option<PathBuf>,
    /// Before FB-10: these images, when there was no folder.
    #[serde(default)]
    files: Vec<PathBuf>,
    /// Before FB-10: the dissolve into the next slide (0: cut).
    #[serde(default)]
    fade_ms: Option<u32>,
}

impl From<SlideshowFile> for Slideshow {
    fn from(file: SlideshowFile) -> Self {
        let mut slides = file.slides;
        if slides.is_empty() {
            if let Some(folder) = file.folder {
                slides.push(Slide::new(SlideContent::Folder { folder }));
            } else if !file.files.is_empty() {
                slides.push(Slide::new(SlideContent::Images { files: file.files }));
            }
        }
        let transition = file.transition.unwrap_or_else(|| match file.fade_ms {
            Some(0) => TransitionSpec {
                kind: TransitionKind::Cut,
                duration_ms: 0,
                color: Rgba::BLACK,
            },
            Some(ms) => TransitionSpec {
                duration_ms: ms,
                ..default_transition()
            },
            None => default_transition(),
        });
        Self {
            slides,
            size: file.size,
            interval_ms: file.interval_ms,
            transition,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::SourceKind;

    /// Old projects keep their slideshows: a folder or a list of images,
    /// the interval and the fade.
    #[test]
    fn old_slideshows_read_as_slides() {
        let old: SourceKind = serde_json::from_str(
            r#"{"type":"slideshow","folder":"/Announcements","interval_ms":8000,"fade_ms":0}"#,
        )
        .expect("json");
        let SourceKind::Slideshow(show) = old else {
            panic!("{old:?}")
        };
        assert_eq!(show.interval_ms, 8000);
        assert_eq!(show.transition.kind, TransitionKind::Cut);
        assert!(matches!(
            &show.slides[..],
            [Slide { content: SlideContent::Folder { folder }, .. }] if folder == Path::new("/Announcements")
        ));
        let old: SourceKind = serde_json::from_str(
            r#"{"type":"slideshow","files":["/a.png","/b.png"],"interval_ms":5000}"#,
        )
        .expect("json");
        let SourceKind::Slideshow(show) = old else {
            panic!("{old:?}")
        };
        assert_eq!(
            (show.transition.kind, show.transition.duration_ms),
            (TransitionKind::Fade, 1000)
        );
        let steps = show.timeline(None);
        assert_eq!(steps.len(), 2);
        assert_eq!(
            (steps[1].image, steps[1].time_ms, steps[1].fade_ms),
            (1, 5000, 1000)
        );
        // Written in today's shape, and read back the same.
        let json = serde_json::to_string(&SourceKind::Slideshow(show.clone())).expect("json");
        assert!(
            !json.contains("fade_ms") && json.contains("slides"),
            "{json}"
        );
        let back: SourceKind = serde_json::from_str(&json).expect("json");
        assert_eq!(back, SourceKind::Slideshow(show));
    }

    /// Designed slides show once, folders once per image; times and
    /// transitions fall back to the slideshow's.
    #[test]
    fn slides_expand_and_take_the_show_defaults() {
        let mut designed = Slide::new(SlideContent::Designed { items: Vec::new() });
        designed.time = SlideTime::Ms(8000);
        let folder = Slide::new(SlideContent::Folder {
            folder: "/Photos".into(),
        });
        let mut video = Slide::new(SlideContent::Designed { items: Vec::new() });
        video.time = SlideTime::UntilVideoEnds;
        video.transition = Some(TransitionSpec {
            kind: TransitionKind::Dip,
            duration_ms: 600,
            color: Rgba::BLACK,
        });
        let show = Slideshow::new(vec![designed, folder, video]);
        // The folder's images aren't known yet: it shows nothing.
        assert_eq!(show.timeline(None).len(), 2);
        let mut facts = SlideFacts::default();
        facts.images.insert(show.slides[1].id, 2);
        let steps = show.timeline(Some(&facts));
        let summary: Vec<_> = steps
            .iter()
            .map(|s| (s.slide, s.image, s.time_ms, s.fade_ms))
            .collect();
        assert_eq!(
            summary,
            [
                (0, 0, 8000, 1000),
                (1, 0, 5000, 1000),
                (1, 1, 5000, 1000),
                (2, 0, 5000, 600)
            ]
        );
        facts.video_ms.insert(show.slides[2].id, 42_000);
        assert_eq!(show.timeline(Some(&facts))[3].time_ms, 42_000);
    }
}
