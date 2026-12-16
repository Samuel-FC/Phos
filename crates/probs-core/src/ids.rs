//! Typed ids. Every id is a random UUID, so ids stay unique across projects:
//! the per-Mac output bindings are keyed by screen id (ADR-009), and items can
//! be copied between projects without clashing.

use std::fmt;
use std::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

macro_rules! id_type {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
            JsonSchema,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// A new random id.
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Uuid::parse_str(s).map(Self)
            }
        }
    };
}

id_type!(
    /// An output screen (a canvas: LED wall, side screen, stage, livestream).
    ScreenId
);
id_type!(
    /// A scene in the global, ordered scene list.
    SceneId
);
id_type!(
    /// A section of the scene list: a header row with a title and colour
    /// (FB-08).
    SectionId
);
id_type!(
    /// A reusable element (OBS "source"): image, video, text, lyrics, camera…
    SourceId
);
id_type!(
    /// One placement of a source in a scene on a screen (a layer).
    ItemId
);
id_type!(
    /// A slide of a slideshow (FB-10).
    SlideId
);
id_type!(
    /// A timer definition.
    TimerId
);
id_type!(
    /// A stage message.
    MessageId
);
id_type!(
    /// A song in this Mac's song library.
    SongId
);
id_type!(
    /// An entry of a playlist (FB-13): a song or a Bible passage.
    EntryId
);
id_type!(
    /// A physical output of a screen on this Mac (a display, later a
    /// DeckLink port or an NDI sender).
    OutputId
);

/// A theme (FB-20): a look the whole service switches to at once, such as
/// "Sermon". [`ThemeId::DEFAULT`] is the project's own look (every element's
/// own file); it is not listed in [`crate::model::Project::themes`].
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct ThemeId(pub Uuid);

impl ThemeId {
    /// The default theme (the nil UUID).
    pub const DEFAULT: Self = Self(Uuid::nil());

    /// A new random id.
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    pub fn is_default(self) -> bool {
        self == Self::DEFAULT
    }
}

/// The default theme, unlike the other ids' random default.
impl Default for ThemeId {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl fmt::Display for ThemeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl FromStr for ThemeId {
    type Err = uuid::Error;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::parse_str(s).map(Self)
    }
}
