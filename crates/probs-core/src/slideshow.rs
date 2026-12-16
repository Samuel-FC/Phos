//! Slideshows (FB-10): slides one after the other, each a small scene of
//! its own. A slideshow is one element placed in scenes; one playhead per
//! slideshow ([`crate::live::SlideshowLive`]) shows the same slide
//! everywhere.
//!
//! Every slide is designed (Samuel's slideshow feedback, 2026-12-16): an
//! image becomes a slide of its own, with the image as one layer (a
//! slide-only element, contained in the slide). A slideshow follows its
//! folders: the app lists them and sends what they hold
//! (`slideshow.folder_sync`); new images join as slides, and the slides of
//! images that went go too, unless layers were added to them.
//!
//! Folder and images slides ([`SlideContent::Folder`], [`SlideContent::Images`])
//! are only read: from older projects and the API. [`settle`] turns them
//! into image slides and followed folders, so a project holds designed
//! slides only. Projects from before FB-10 stored `folder`, `files`,
//! `interval_ms` and `fade_ms`; they are read into such a slide first
//! ([`SlideshowFile`]).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::ids::{SlideId, SourceId};
use crate::live::{SlideFacts, SlideStep};
use crate::model::{
    Project, SceneItem, Size, Source, SourceKind, Transform, TransitionKind, TransitionSpec,
};
use crate::props::{PropValue, Rgba, keys};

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
    /// The folders it follows: each of their images is a slide, and new
    /// ones join by themselves.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub follows: Vec<FollowedFolder>,
}

/// A folder a slideshow follows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FollowedFolder {
    pub folder: PathBuf,
    /// The images seen there (file names), so a slide deleted by hand
    /// doesn't come back.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub known: BTreeSet<String>,
    /// The slide its images go after while none of them is left (`None`:
    /// the start).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<SlideId>,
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
    /// The image it was made from, if it was made from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<SlideImage>,
}

/// The image a slide was made from (one slide per image).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SlideImage {
    pub file: PathBuf,
    /// Made by following its folder: it goes when the file goes, unless
    /// layers were added to it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub followed: bool,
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
    /// Every image of the folder as a slide of its own, following the
    /// folder (only read: becomes a followed folder).
    Folder { folder: PathBuf },
    /// These images, a slide each (only read: becomes image slides).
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
            image: None,
        }
    }

    /// Its name as lists show it: its own, else its image's file name
    /// (without the extension), or "Slide n" (`index` counted from 0).
    pub fn label(&self, index: usize) -> String {
        if let Some(name) = &self.name {
            return name.clone();
        }
        match &self.image {
            Some(image) => file_stem(&image.file),
            None => format!("Slide {}", index + 1),
        }
    }

    /// The slide's layers.
    pub fn items(&self) -> &[SceneItem] {
        match &self.content {
            SlideContent::Designed { items } => items,
            _ => &[],
        }
    }

    /// Whether it was made by following `folder`, for its image `name`.
    pub fn follows(&self, folder: &Path, name: &str) -> bool {
        self.image.as_ref().is_some_and(|image| {
            image.followed
                && image.file.parent() == Some(folder)
                && image.file.file_name().is_some_and(|n| n == name)
        })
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
            follows: Vec::new(),
        }
    }

    /// Every image of `folder`, a slide each, following the folder.
    pub fn of_folder(folder: PathBuf) -> Self {
        Self::new(vec![Slide::new(SlideContent::Folder { folder })])
    }

    /// These images, a slide each.
    pub fn of_images(files: Vec<PathBuf>) -> Self {
        Self::new(vec![Slide::new(SlideContent::Images { files })])
    }

    /// The slides in the order they show, each with its time and
    /// transition (an until-its-video-ends slide's time from `facts`).
    pub fn timeline(&self, facts: Option<&SlideFacts>) -> Vec<SlideStep> {
        self.slides
            .iter()
            .enumerate()
            .map(|(index, slide)| {
                let video_ms = facts.and_then(|f| f.video_ms.get(&slide.id)).copied();
                let transition = self.transition_of(slide);
                let fade_ms = match transition.kind {
                    TransitionKind::Cut => 0,
                    _ => u64::from(transition.duration_ms),
                };
                SlideStep {
                    slide: index,
                    time_ms: self.time_of(slide, video_ms),
                    fade_ms,
                }
            })
            .collect()
    }

    /// The step (in [`Slideshow::timeline`]) where slide `index` starts:
    /// what `slideshow.go_to` takes to show it.
    pub fn first_step(&self, index: usize, facts: Option<&SlideFacts>) -> Option<usize> {
        self.timeline(facts).iter().position(|s| s.slide == index)
    }

    /// The folders it follows.
    pub fn folders(&self) -> impl Iterator<Item = &Path> {
        self.follows.iter().map(|f| f.folder.as_path())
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

/// A slide made from `file`, showing it whole as its one layer (a new
/// slide-only element), at a slideshow's `size`.
pub fn image_slide(project: &mut Project, size: Size, file: PathBuf, followed: bool) -> Slide {
    let mut element = Source::new(file_stem(&file), SourceKind::Image { path: file.clone() });
    element.slide_only = true;
    element
        .props
        .set(keys::FIT, PropValue::Text(keys::FIT_CONTAIN.into()));
    let id = element.id;
    project.sources.insert(id, element);
    Slide {
        image: Some(SlideImage { file, followed }),
        ..Slide::new(SlideContent::Designed {
            items: vec![SceneItem::new(id, Transform::fill(size))],
        })
    }
}

/// Turns folder and images slides (from older projects and the API) into
/// one slide per image and followed folders, so a project holds designed
/// slides only. A folder's slides come with its first
/// [`sync_folder`]. Returns whether anything changed.
pub fn settle(project: &mut Project) -> bool {
    let unsettled: Vec<SourceId> = project
        .sources
        .values()
        .filter(|s| match &s.kind {
            SourceKind::Slideshow(show) => show
                .slides
                .iter()
                .any(|slide| !matches!(slide.content, SlideContent::Designed { .. })),
            _ => false,
        })
        .map(|s| s.id)
        .collect();
    for id in &unsettled {
        let Some(SourceKind::Slideshow(show)) = project.sources.get(id).map(|s| &s.kind) else {
            continue;
        };
        let mut show = show.clone();
        let mut slides = Vec::with_capacity(show.slides.len());
        for slide in std::mem::take(&mut show.slides) {
            match slide.content {
                SlideContent::Designed { .. } => slides.push(slide),
                SlideContent::Images { files } => {
                    for (n, file) in files.into_iter().enumerate() {
                        let made = image_slide(project, show.size, file, false);
                        slides.push(Slide {
                            // The first keeps the id, so a reply still names it.
                            id: if n == 0 { slide.id } else { made.id },
                            name: None,
                            time: slide.time,
                            transition: slide.transition,
                            ..made
                        });
                    }
                }
                SlideContent::Folder { folder } => {
                    if !show.follows.iter().any(|f| f.folder == folder) {
                        show.follows.push(FollowedFolder {
                            folder,
                            known: BTreeSet::new(),
                            after: slides.last().map(|s: &Slide| s.id),
                        });
                    }
                }
            }
        }
        show.slides = slides;
        if let Some(source) = project.sources.get_mut(id) {
            source.kind = SourceKind::Slideshow(show);
        }
    }
    !unsettled.is_empty()
}

/// What a followed `folder` holds now: its images' file names, in name
/// order. New images join as slides, after the folder's last slide (or
/// where the folder was added); the slides of images that went go too,
/// unless layers were added to them. Returns whether anything changed;
/// a folder the slideshow doesn't follow changes nothing.
pub fn sync_folder(
    project: &mut Project,
    source: SourceId,
    folder: &Path,
    files: &[String],
) -> bool {
    let Some(SourceKind::Slideshow(show)) = project.sources.get(&source).map(|s| &s.kind) else {
        return false;
    };
    let Some(f) = show.follows.iter().position(|f| f.folder == folder) else {
        return false;
    };
    let mut show = show.clone();
    let present: BTreeSet<&str> = files.iter().map(String::as_str).collect();
    let gone: Vec<String> = show.follows[f]
        .known
        .iter()
        .filter(|name| !present.contains(name.as_str()))
        .cloned()
        .collect();
    let new: Vec<&String> = files
        .iter()
        .filter(|name| !show.follows[f].known.contains(*name))
        .collect();
    if gone.is_empty() && new.is_empty() {
        return false;
    }
    for name in &gone {
        // Only its own image on it: nothing was added, so it goes.
        let untouched = |slide: &Slide| {
            slide.items().iter().all(|item| {
                project
                    .sources
                    .get(&item.source)
                    .is_some_and(|s| s.slide_only)
            }) && slide.items().len() <= 1
        };
        if let Some(index) = show.slides.iter().position(|s| s.follows(folder, name))
            && untouched(&show.slides[index])
        {
            show.slides.remove(index);
            // With none of its slides left, its images come back after the
            // slide that was before them.
            let from_folder = |s: &Slide| {
                s.image
                    .as_ref()
                    .is_some_and(|i| i.followed && i.file.parent() == Some(folder))
            };
            if !show.slides.iter().any(from_folder) {
                show.follows[f].after = index.checked_sub(1).map(|i| show.slides[i].id);
            }
        }
        show.follows[f].known.remove(name);
    }
    for name in new {
        show.follows[f].known.insert(name.clone());
        if show.slides.iter().any(|s| s.follows(folder, name)) {
            // Its slide stayed (layers were added) and the file is back.
            continue;
        }
        let at = match show.slides.iter().rposition(|s| {
            s.image
                .as_ref()
                .is_some_and(|i| i.followed && i.file.parent() == Some(folder))
        }) {
            Some(last) => last + 1,
            None => show.follows[f]
                .after
                .and_then(|after| show.slides.iter().position(|s| s.id == after))
                .map_or(0, |i| i + 1),
        };
        let slide = image_slide(project, show.size, folder.join(name), true);
        show.slides.insert(at, slide);
    }
    if let Some(s) = project.sources.get_mut(&source) {
        s.kind = SourceKind::Slideshow(show);
    }
    true
}

/// Stops following `folder`: its slides stay, as slides of their own.
/// Returns whether it was followed.
pub fn unfollow(show: &mut Slideshow, folder: &Path) -> bool {
    let before = show.follows.len();
    show.follows.retain(|f| f.folder != folder);
    for slide in &mut show.slides {
        if let Some(image) = &mut slide.image
            && image.followed
            && image.file.parent() == Some(folder)
        {
            image.followed = false;
        }
    }
    show.follows.len() != before
}

/// Drops the slide-only elements no layer shows any more (their slide
/// went). Returns whether any went.
pub fn drop_unused_slide_images(project: &mut Project) -> bool {
    if !project.sources.values().any(|s| s.slide_only) {
        return false;
    }
    let mut used = BTreeSet::new();
    for screen in &project.screens {
        for instance in screen.instances.values() {
            used.extend(instance.items.iter().map(|i| i.source));
        }
    }
    for source in project.sources.values() {
        if let SourceKind::Slideshow(show) = &source.kind {
            for slide in &show.slides {
                used.extend(slide.items().iter().map(|i| i.source));
            }
        }
    }
    let before = project.sources.len();
    project
        .sources
        .retain(|id, s| !s.slide_only || used.contains(id));
    project.sources.len() != before
}

/// Keeps each image slide's `image` in step with its image layer: a
/// changed file is no longer the followed folder's, and a slide whose
/// image layer was removed is no longer an image slide (its file leaving
/// the folder then changes nothing). Returns whether anything changed.
pub fn refresh_slide_images(project: &mut Project) -> bool {
    let mut changes = Vec::new();
    for source in project.sources.values() {
        let SourceKind::Slideshow(show) = &source.kind else {
            continue;
        };
        for (index, slide) in show.slides.iter().enumerate() {
            let Some(image) = &slide.image else {
                continue;
            };
            let file =
                slide
                    .items()
                    .iter()
                    .find_map(|item| match project.sources.get(&item.source) {
                        Some(Source {
                            slide_only: true,
                            kind: SourceKind::Image { path },
                            ..
                        }) => Some(path),
                        _ => None,
                    });
            let now = match file {
                Some(path) if *path == image.file => continue,
                Some(path) => Some(SlideImage {
                    file: path.clone(),
                    followed: false,
                }),
                None => None,
            };
            changes.push((source.id, index, now));
        }
    }
    let changed = !changes.is_empty();
    for (source, index, image) in changes {
        if let Some(SourceKind::Slideshow(show)) =
            project.sources.get_mut(&source).map(|s| &mut s.kind)
            && let Some(slide) = show.slides.get_mut(index)
        {
            slide.image = image;
        }
    }
    changed
}

fn file_stem(path: &Path) -> String {
    path.file_stem().or_else(|| path.file_name()).map_or_else(
        || path.display().to_string(),
        |n| n.to_string_lossy().into_owned(),
    )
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
    #[serde(default)]
    follows: Vec<FollowedFolder>,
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
            follows: file.follows,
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
        // Written in today's shape, and read back the same.
        let json = serde_json::to_string(&SourceKind::Slideshow(show.clone())).expect("json");
        assert!(
            !json.contains("fade_ms") && json.contains("slides"),
            "{json}"
        );
        let back: SourceKind = serde_json::from_str(&json).expect("json");
        assert_eq!(back, SourceKind::Slideshow(show));
    }

    /// One step per slide; times and transitions fall back to the
    /// slideshow's.
    #[test]
    fn slides_take_the_show_defaults() {
        let mut designed = Slide::new(SlideContent::Designed { items: Vec::new() });
        designed.time = SlideTime::Ms(8000);
        let plain = Slide::new(SlideContent::Designed { items: Vec::new() });
        let mut video = Slide::new(SlideContent::Designed { items: Vec::new() });
        video.time = SlideTime::UntilVideoEnds;
        video.transition = Some(TransitionSpec {
            kind: TransitionKind::Dip,
            duration_ms: 600,
            color: Rgba::BLACK,
        });
        let show = Slideshow::new(vec![designed, plain, video]);
        let summary: Vec<_> = show
            .timeline(None)
            .iter()
            .map(|s| (s.slide, s.time_ms, s.fade_ms))
            .collect();
        assert_eq!(summary, [(0, 8000, 1000), (1, 5000, 1000), (2, 5000, 600)]);
        let mut facts = SlideFacts::default();
        facts.video_ms.insert(show.slides[2].id, 42_000);
        assert_eq!(show.timeline(Some(&facts))[2].time_ms, 42_000);
    }

    fn project_with(show: Slideshow) -> (Project, SourceId) {
        let mut project = Project::default();
        let source = Source::new("Announcements", SourceKind::Slideshow(show));
        let id = source.id;
        project.sources.insert(id, source);
        (project, id)
    }

    fn show(project: &Project, id: SourceId) -> &Slideshow {
        match &project.sources[&id].kind {
            SourceKind::Slideshow(show) => show,
            other => panic!("{other:?}"),
        }
    }

    fn labels(project: &Project, id: SourceId) -> Vec<String> {
        let show = show(project, id);
        show.slides
            .iter()
            .enumerate()
            .map(|(i, s)| s.label(i))
            .collect()
    }

    /// Picked images become a slide each, with the image as a slide-only
    /// layer that fits inside; the elements go when their slides go.
    #[test]
    fn images_become_a_slide_each() {
        let mut images = Slide::new(SlideContent::Images {
            files: vec!["/p/a.jpg".into(), "/p/b.png".into()],
        });
        images.time = SlideTime::Ms(3000);
        let first = images.id;
        let (mut project, id) = project_with(Slideshow::new(vec![images]));
        assert!(settle(&mut project));
        assert!(!settle(&mut project), "once");
        assert_eq!(labels(&project, id), ["a", "b"]);
        let slides = &show(&project, id).slides;
        assert_eq!(slides[0].id, first, "the first keeps its id");
        assert_eq!(slides[1].time, SlideTime::Ms(3000));
        let element = &project.sources[&slides[0].items()[0].source];
        assert!(element.slide_only);
        assert_eq!(
            element.props.get(keys::FIT),
            Some(&PropValue::Text("contain".into()))
        );
        assert_eq!(
            slides[0].items()[0].transform,
            Transform::fill(DEFAULT_SIZE)
        );
        // A slide removed: its element is no longer needed.
        if let SourceKind::Slideshow(show) = &mut project.sources[&id].kind {
            show.slides.remove(0);
        }
        assert!(drop_unused_slide_images(&mut project));
        assert_eq!(project.sources.values().filter(|s| s.slide_only).count(), 1);

        // Its image changed: the slide follows (named after the new file).
        assert!(!refresh_slide_images(&mut project), "in step");
        let image = show(&project, id).slides[0].items()[0].source;
        if let Some(Source {
            kind: SourceKind::Image { path },
            ..
        }) = project.sources.get_mut(&image)
        {
            *path = "/p/c.jpg".into();
        }
        assert!(refresh_slide_images(&mut project));
        assert_eq!(labels(&project, id), ["c"]);
        // Its image layer removed: no longer an image slide.
        if let SourceKind::Slideshow(show) = &mut project.sources[&id].kind
            && let SlideContent::Designed { items } = &mut show.slides[0].content
        {
            items.clear();
        }
        assert!(refresh_slide_images(&mut project));
        assert_eq!(labels(&project, id), ["Slide 1"]);
    }

    /// A followed folder: new images join after its slides, gone ones go
    /// (unless layers were added), and a slide deleted by hand stays gone.
    #[test]
    fn a_followed_folder_keeps_its_slides_current() {
        let welcome = Slide::new(SlideContent::Designed { items: Vec::new() });
        let folder = Slide::new(SlideContent::Folder {
            folder: "/Photos".into(),
        });
        let end = Slide {
            name: Some("End".into()),
            ..Slide::new(SlideContent::Designed { items: Vec::new() })
        };
        let (mut project, id) = project_with(Slideshow::new(vec![welcome, folder, end]));
        settle(&mut project);
        assert_eq!(
            labels(&project, id),
            ["Slide 1", "End"],
            "no images known yet"
        );
        let files = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let folder = Path::new("/Photos");
        assert!(sync_folder(
            &mut project,
            id,
            folder,
            &files(&["1.jpg", "2.jpg"])
        ));
        assert!(!sync_folder(
            &mut project,
            id,
            folder,
            &files(&["1.jpg", "2.jpg"])
        ));
        assert_eq!(
            labels(&project, id),
            ["Slide 1", "1", "2", "End"],
            "where the folder was"
        );
        assert!(!sync_folder(
            &mut project,
            id,
            Path::new("/Other"),
            &files(&["x.jpg"])
        ));

        // A new image joins after the folder's slides.
        sync_folder(
            &mut project,
            id,
            folder,
            &files(&["1.jpg", "2.jpg", "3.jpg"]),
        );
        assert_eq!(labels(&project, id), ["Slide 1", "1", "2", "3", "End"]);

        // Slide "1" gets a text on top; slide "3" is deleted by hand.
        let text = Source::new("Caption", SourceKind::Text);
        let text_id = text.id;
        project.sources.insert(text_id, text);
        if let SourceKind::Slideshow(show) = &mut project.sources[&id].kind {
            if let SlideContent::Designed { items } = &mut show.slides[1].content {
                items.push(SceneItem::new(text_id, Transform::fill(DEFAULT_SIZE)));
            }
            show.slides.remove(3);
        }
        // "1" and "2" leave the folder: "2" goes, "1" stays (it has a text).
        sync_folder(&mut project, id, folder, &files(&["3.jpg"]));
        assert_eq!(
            labels(&project, id),
            ["Slide 1", "1", "End"],
            "3 stays deleted"
        );
        drop_unused_slide_images(&mut project);
        assert!(project.sources.contains_key(&text_id));
        // "1" comes back: its slide is still there, so no second one.
        sync_folder(&mut project, id, folder, &files(&["1.jpg", "3.jpg"]));
        assert_eq!(labels(&project, id), ["Slide 1", "1", "End"]);

        // Unfollowed: the slides stay, as slides of their own.
        if let SourceKind::Slideshow(show) = &mut project.sources[&id].kind {
            assert!(unfollow(show, folder));
            assert!(show.follows.is_empty());
            assert!(
                show.slides
                    .iter()
                    .all(|s| !s.image.as_ref().is_some_and(|i| i.followed))
            );
        }
        assert!(!sync_folder(&mut project, id, folder, &files(&["4.jpg"])));
    }
}
