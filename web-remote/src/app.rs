//! The remote's page: a light per livestream in the header, the scenes with
//! Transition All, and tabs: Lyrics, Bible and Slideshows (each with its
//! playlist and slides to tap), timers, stage messages and themes (FB-67).
//! On an iPad two panes that scroll on their own: scenes left, which fold
//! away to a strip, and the tabs right. On a phone one page, with Scenes as
//! the first tab (`style.css`).

use leptos::prelude::*;
use serde_json::json;

use crate::link::{self, Link, LinkState};
use crate::status::{Entry, Scene, SceneState, Slide, position};

/// From this width (CSS pixels) there are two panes: an iPad, also upright.
const WIDE: f64 = 760.0;

fn is_wide() -> bool {
    window()
        .inner_width()
        .ok()
        .and_then(|w| w.as_f64())
        .is_some_and(|w| w >= WIDE)
}

#[component]
pub fn App() -> impl IntoView {
    let link = link::start();
    provide_context(link);
    let wide = RwSignal::new(is_wide());
    let resized = window_event_listener(leptos::ev::resize, move |_| {
        if wide.get_untracked() != is_wide() {
            wide.set(is_wide());
        }
    });
    on_cleanup(move || resized.remove());
    view! {
        <main class="remote" class:wide=move || wide.get()>
            <Header/>
            <Show when=move || link.state.get() == LinkState::Unauthorized>
                <TokenPrompt/>
            </Show>
            <div class="panes">
                <Show when=move || wide.get()>
                    <ScenesPane/>
                </Show>
                <Tabs wide/>
            </div>
            <Show when=move || link.toast.get().is_some()>
                <div class="toast" role="status">{move || link.toast.get().unwrap_or_default()}</div>
            </Show>
        </main>
    }
}

fn link() -> Link {
    expect_context::<Link>()
}

#[component]
fn Header() -> impl IntoView {
    let link = link();
    let state = move || match link.state.get() {
        LinkState::Connected => ("ok", "● Connected".to_owned()),
        LinkState::Connecting => ("wait", "● Connecting…".to_owned()),
        LinkState::Unauthorized => ("bad", "● Token needed".to_owned()),
        LinkState::Offline(why) => ("bad", format!("● Offline: {why}")),
    };
    view! {
        <header>
            <div class="brand">
                <StreamLights/>
                <h1>"Phos Remote"</h1>
            </div>
            <span class=move || format!("link {}", state().0)>{move || state().1}</span>
        </header>
    }
}

/// A light per livestream (L-03, FB-47): green while live, orange while it
/// connects, red while it reconnects, grey when off. Its name and state on
/// hover; starting and stopping happen on the Mac.
#[component]
fn StreamLights() -> impl IntoView {
    let link = link();
    let streams = Memo::new(move |_| link.status.with(|s| s.streams.clone()));
    view! {
        <For
            each=move || streams.get()
            key=|s| (s.id.clone(), s.name.clone(), s.state())
            let:stream
        >
            {
                let (state, light) = stream.state();
                let label = format!("{}: {state}", stream.name);
                view! {
                    <span class=format!("stream-light {light}") role="img" title=label.clone() aria-label=label>
                        <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                            <path fill="currentColor" d=BROADCAST/>
                        </svg>
                    </span>
                }
            }
        </For>
    }
}

/// A dot with two waves either side.
const BROADCAST: &str = "M12 10a2 2 0 1 1 0 4 2 2 0 0 1 0-4zM7.76 7.76l1.42 1.42a4 4 0 0 0 0 5.64l-1.42 1.42a6 6 0 0 1 0-8.48zm8.48 0a6 6 0 0 1 0 8.48l-1.42-1.42a4 4 0 0 0 0-5.64l1.42-1.42zM4.93 4.93l1.41 1.41a8 8 0 0 0 0 11.32l-1.41 1.41a10 10 0 0 1 0-14.14zm14.14 0a10 10 0 0 1 0 14.14l-1.41-1.41a8 8 0 0 0 0-11.32l1.41-1.41z";

#[component]
fn TokenPrompt() -> impl IntoView {
    let token = RwSignal::new(link::token());
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        link::set_token(&token.get_untracked());
    };
    view! {
        <form class="card token" on:submit=submit>
            <label for="token">"This Phos requires a token. Copy it from Settings → Remote control."</label>
            <div class="row">
                <input id="token" type="password" autocomplete="off" autocapitalize="off" spellcheck="false"
                    prop:value=move || token.get()
                    on:input=move |ev| token.set(event_target_value(&ev))/>
                <button type="submit" class="primary">"Connect"</button>
            </div>
        </form>
    }
}

/// The left pane on an iPad: the scenes scroll, Transition All stays below
/// them. Folded, a strip with both buttons is left (FB-67).
#[component]
fn ScenesPane() -> impl IntoView {
    let folded = RwSignal::new(link::scenes_folded());
    let fold = move |to: bool| {
        folded.set(to);
        link::keep_scenes_folded(to);
    };
    view! {
        <div class="scenes-pane" class:folded=move || folded.get()>
            <button
                class="fold"
                aria-expanded=move || (!folded.get()).to_string()
                aria-label=move || if folded.get() { "Show scenes" } else { "Hide scenes" }
                on:click=move |_| fold(!folded.get_untracked())
            >
                <span>"SCENES"</span>
                <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
                    <path fill="currentColor" d=CHEVRON_LEFT/>
                </svg>
            </button>
            <Show when=move || !folded.get()>
                <div class="scroll">
                    <Scenes/>
                </div>
            </Show>
            <TransitionAll/>
        </div>
    }
}

/// Points left: the pane folds away to the left; turned round when folded.
const CHEVRON_LEFT: &str = "M15.4 5.4 14 4l-8 8 8 8 1.4-1.4L8.8 12z";

/// Only with a Studio screen: in Direct mode a tap already goes live (FB-37).
#[component]
fn TransitionAll() -> impl IntoView {
    let link = link();
    view! {
        <Show when=move || link.status.with(|s| s.studio())>
            <button class="transition" on:click=|_| link::send(json!({"type": "transition.all"}))>
                "TRANSITION ALL"
            </button>
        </Show>
    }
}

#[component]
fn Scenes() -> impl IntoView {
    let link = link();
    let groups = Memo::new(move |_| link.status.with(|s| s.scene_groups()));
    view! {
        <section>
            <Show
                when=move || !groups.with(Vec::is_empty)
                fallback=|| view! { <p class="empty">"No scenes yet."</p> }
            >
                {move || {
                    groups
                        .get()
                        .into_iter()
                        .map(|(section, scenes)| {
                            view! {
                                {section.map(|name| view! { <h3>{name}</h3> })}
                                <div class="scenes">
                                    {scenes.into_iter().map(|scene| view! { <SceneButton scene/> }).collect_view()}
                                </div>
                            }
                        })
                        .collect_view()
                }}
            </Show>
        </section>
    }
}

#[component]
fn SceneButton(scene: Scene) -> impl IntoView {
    let link = link();
    let id = scene.id.clone();
    let state = Memo::new(move |_| link.status.with(|s| s.scene_state(&id)));
    let stripe = scene
        .color
        .as_deref()
        .map(|c| format!("--scene: {}", &c[..c.len().min(7)]))
        .unwrap_or_default();
    // A tap puts the scene on program at once, also on Studio screens
    // (FB-17): the remote works as in Direct mode.
    let take = scene.id.clone();
    view! {
        <button
            class="scene"
            class:live=move || state.get() == SceneState::Live
            class:cued=move || state.get() == SceneState::Cued
            style=stripe
            on:click=move |_| link::send(json!({"type": "scene.take", "scene": take}))
        >
            <span class="name">{scene.name}</span>
            <span class="tag">
                {move || match state.get() {
                    SceneState::Live => "LIVE",
                    SceneState::Cued => "PREVIEW",
                    SceneState::Idle => "",
                }}
            </span>
        </button>
    }
}

/// The tabs. Scenes is one only on a phone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Scenes,
    Lyrics,
    Bible,
    Slideshows,
    Timers,
    Message,
    Themes,
}

/// The remote stays on the tab tapped; until one is, a phone shows the
/// scenes and an iPad what the Mac presents (lyrics or the Bible). A red dot
/// marks a tab that is on air. Timers and Themes are there once the project
/// has some.
#[component]
fn Tabs(wide: RwSignal<bool>) -> impl IntoView {
    let link = link();
    let chosen = RwSignal::new(None::<Pane>);
    let panes = Memo::new(move |_| {
        let mut panes = Vec::new();
        if !wide.get() {
            panes.push(Pane::Scenes);
        }
        panes.extend([Pane::Lyrics, Pane::Bible, Pane::Slideshows]);
        link.status.with(|s| {
            if !s.timers.is_empty() {
                panes.push(Pane::Timers);
            }
            panes.push(Pane::Message);
            if s.themes.len() > 1 {
                panes.push(Pane::Themes);
            }
        });
        panes
    });
    let pane = Memo::new(move |_| {
        let chosen = chosen.get().filter(|p| panes.with(|all| all.contains(p)));
        chosen.unwrap_or_else(|| {
            if !wide.get() {
                Pane::Scenes
            } else if link.status.with(|s| s.presenting == "bible") {
                Pane::Bible
            } else {
                Pane::Lyrics
            }
        })
    });
    // Anything of it on screen, also when another song or passage is
    // selected.
    let on_air = move |p: Pane| {
        link.status.with(|s| match p {
            Pane::Lyrics => s.lyrics.current.is_some(),
            Pane::Bible => s.bible.current.is_some(),
            Pane::Slideshows => s.slideshows.iter().any(|s| s.on_air && s.order.is_some()),
            Pane::Message => s.message.is_some(),
            Pane::Scenes | Pane::Timers | Pane::Themes => false,
        })
    };
    let tab = move |p: Pane| {
        let (label, icon) = match p {
            Pane::Scenes => ("Scenes", LAYERS),
            Pane::Lyrics => ("Lyrics", MUSIC_NOTE),
            Pane::Bible => ("Bible", BOOK),
            Pane::Slideshows => ("Slides", PICTURES),
            Pane::Timers => ("Timers", CLOCK),
            Pane::Message => ("Message", BUBBLE),
            Pane::Themes => ("Themes", DROP),
        };
        view! {
            <button
                role="tab"
                class:active=move || pane.get() == p
                aria-selected=move || (pane.get() == p).to_string()
                on:click=move |_| {
                    chosen.set(Some(p));
                    // A phone scrolls the page: each tab starts at its top.
                    window().scroll_to_with_x_and_y(0.0, 0.0);
                }
            >
                <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                    <path fill="currentColor" d=icon/>
                </svg>
                <span>{label}</span>
                <Show when=move || on_air(p)>
                    <span class="dot" title="On air"></span>
                </Show>
            </button>
        }
    };
    view! {
        <section class="tabs-pane">
            <div class="tabs" role="tablist">
                {move || panes.get().into_iter().map(tab).collect_view()}
            </div>
            {move || {
                let content = match pane.get() {
                    Pane::Scenes => view! { <Scenes/><TransitionAll/> }.into_any(),
                    Pane::Lyrics => view! { <Lyrics/> }.into_any(),
                    Pane::Bible => view! { <Bible/> }.into_any(),
                    Pane::Slideshows => view! { <Slideshows/> }.into_any(),
                    Pane::Timers => view! { <Timers/> }.into_any(),
                    Pane::Message => view! { <Messages/> }.into_any(),
                    Pane::Themes => view! { <Themes/> }.into_any(),
                };
                // A new box per tab, so each starts scrolled to its top.
                view! { <div class="scroll">{content}</div> }
            }}
        </section>
    }
}

/// Two stacked sheets.
const LAYERS: &str =
    "M12 3 2 8.5 12 14l10-5.5L12 3zM4.1 12.2 2 13.4l10 5.6 10-5.6-2.1-1.2L12 16.6l-7.9-4.4z";
/// A clock at four o'clock.
const CLOCK: &str = "M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20zm0 2a8 8 0 1 1 0 16 8 8 0 0 1 0-16zm-1 3v5.6l4.2 2.5 1-1.7-3.2-1.9V7h-2z";
/// A speech bubble.
const BUBBLE: &str =
    "M4 3h16a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-7l-5 4.5V17H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z";
/// A drop of paint.
const DROP: &str = "M12 2.5S5 10.2 5 15a7 7 0 0 0 14 0c0-4.8-7-12.5-7-12.5z";
/// Two eighth notes.
const MUSIC_NOTE: &str = "M9 18.5a3 3 0 1 1-2-2.83V5l11-2v11.5a3 3 0 1 1-2-2.83V7.2l-7 1.27v10.03z";
/// A closed book with a cross.
const BOOK: &str = "M6 2h12a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2zm5 3v3H8v2h3v7h2v-7h3V8h-3V5h-2z";
/// A framed picture: a sun over hills.
const PICTURES: &str = "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2zm0 2v9.6l4.3-4.3a1 1 0 0 1 1.4 0l3.3 3.3 2.3-2.3a1 1 0 0 1 1.4 0L20 15.6V6H4zm12 1.5a2 2 0 1 1 0 4 2 2 0 0 1 0-4z";

/// A playlist (FB-13): the entries to tap; the selected one is marked.
/// Selecting shows nothing yet. A passage in its own translation shows it.
#[component]
fn Playlist(entries: Signal<Vec<Entry>>, selected: Signal<Option<String>>) -> impl IntoView {
    view! {
        <Show when=move || !entries.with(Vec::is_empty)>
            <ol class="playlist">
                {move || {
                    entries
                        .get()
                        .into_iter()
                        .map(|entry| {
                            let id = entry.id.clone();
                            let mine = entry.id.clone();
                            view! {
                                <li>
                                    <button
                                        class:selected=move || selected.with(|s| s.as_deref() == Some(mine.as_str()))
                                        on:click=move |_| link::send(json!({"type": "playlist.select", "entry": id}))
                                    >
                                        <span>{entry.title}</span>
                                        {entry.translation.map(|t| view! { <span class="abbrev">{t}</span> })}
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ol>
        </Show>
    }
}

/// Previous, Next and Clear for lyrics or the Bible.
#[component]
fn Stepper(prefix: &'static str) -> impl IntoView {
    view! {
        <div class="row stepper">
            <button on:click=move |_| link::send(json!({"type": format!("{prefix}.previous")}))>"◀ Prev"</button>
            <button class="next" on:click=move |_| link::send(json!({"type": format!("{prefix}.next")}))>"Next ▶"</button>
            <button class="clear" on:click=move |_| link::send(json!({"type": format!("{prefix}.clear")}))>"Clear"</button>
        </div>
    }
}

#[component]
fn Lyrics() -> impl IntoView {
    let link = link();
    let lyrics = Memo::new(move |_| link.status.with(|s| s.lyrics.clone()));
    let heading = move || {
        lyrics.with(|l| {
            let mut h = "LYRICS".to_owned();
            if let Some(song) = &l.song {
                h.push_str(" · ");
                h.push_str(&song.title);
            }
            let at = position(l.position, l.slides.len());
            if !at.is_empty() {
                h.push_str(" · ");
                h.push_str(&at);
            }
            h
        })
    };
    view! {
        <section class="lyrics">
            <h2>{heading}</h2>
            <Playlist
                entries=Signal::derive(move || lyrics.with(|l| l.playlist.clone()))
                selected=Signal::derive(move || lyrics.with(|l| l.entry.clone()))
            />
            <div class="now" class:on-air=move || lyrics.with(|l| l.on_air)>
                {move || lyrics.with(|l| {
                    if l.on_air {
                        l.current.clone().unwrap_or_default()
                    } else if l.song.is_some() {
                        "(not on screen)".to_owned()
                    } else {
                        "No song selected.".to_owned()
                    }
                })}
            </div>
            <Stepper prefix="lyrics"/>
            <Slides
                slides=Signal::derive(move || lyrics.with(|l| l.slides.clone()))
                at=Signal::derive(move || lyrics.with(|l| if l.on_air { l.position } else { None }))
                command="lyrics.show_slide"
            />
        </section>
    }
}

/// The slides to tap; the one on screen is marked. A song's slides carry
/// their section's colour and number, as on the Mac.
#[component]
fn Slides(
    slides: Signal<Vec<Slide>>,
    at: Signal<Option<usize>>,
    command: &'static str,
) -> impl IntoView {
    view! {
        <Show when=move || !slides.with(Vec::is_empty)>
            <ol class="slides">
                {move || {
                    slides
                        .get()
                        .into_iter()
                        .enumerate()
                        .map(|(i, slide)| {
                            let colored = slide.color.is_some();
                            let style = slide.color.map(|c| format!("--section: {c}"));
                            view! {
                                <li>
                                    <button
                                        class:on-air=move || at.get() == Some(i)
                                        class:colored=colored
                                        style=style
                                        on:click=move |_| link::send(json!({"type": command, "position": i}))
                                    >
                                        <span class="head">
                                            <span class="label">{slide.label}</span>
                                            <span class="number">{i + 1}</span>
                                        </span>
                                        <span class="text">{slide.text}</span>
                                    </button>
                                </li>
                            }
                        })
                        .collect_view()
                }}
            </ol>
        </Show>
    }
}

#[component]
fn Bible() -> impl IntoView {
    let link = link();
    let bible = Memo::new(move |_| link.status.with(|s| s.bible.clone()));
    let heading = move || {
        bible.with(|b| {
            let mut h = "BIBLE".to_owned();
            if let Some(passage) = &b.passage {
                h.push_str(" · ");
                h.push_str(passage);
            }
            if let Some(t) = &b.translation {
                h.push_str(" (");
                h.push_str(t);
                h.push(')');
            }
            let at = position(b.position, b.slides.len());
            if !at.is_empty() {
                h.push_str(" · ");
                h.push_str(&at);
            }
            h
        })
    };
    view! {
        <section class="bible">
            <h2>{heading}</h2>
            <Playlist
                entries=Signal::derive(move || bible.with(|b| b.playlist.clone()))
                selected=Signal::derive(move || bible.with(|b| b.entry.clone()))
            />
            <div class="now" class:on-air=move || bible.with(|b| b.on_air)>
                {move || bible.with(|b| {
                    if b.on_air {
                        let reference = b.reference.clone().unwrap_or_default();
                        let text = b.current.clone().unwrap_or_default();
                        if reference.is_empty() { text } else { format!("{reference}\n{text}") }
                    } else if b.passage.is_some() {
                        "(not on screen)".to_owned()
                    } else {
                        "No passage selected.".to_owned()
                    }
                })}
            </div>
            <Stepper prefix="bible"/>
            <Slides
                slides=Signal::derive(move || bible.with(|b| b.slides.clone()))
                at=Signal::derive(move || bible.with(|b| if b.on_air { b.position } else { None }))
                command="bible.show_slide"
            />
        </section>
    }
}

/// The themes (FB-20), the one on air lit; shown once the project has
/// themes besides the default one.
#[component]
fn Themes() -> impl IntoView {
    let link = link();
    let themes = Memo::new(move |_| link.status.with(|s| s.themes.clone()));
    let on_air = Memo::new(move |_| link.status.with(|s| s.theme.clone()));
    view! {
        <Show when=move || themes.with(|t| t.len() > 1)>
            <section class="themes">
                <h2>"THEME"</h2>
                <div class="chips">
                    <For each=move || themes.get() key=|t| t.clone() let:theme>
                        {
                            let id = theme.id.clone();
                            let lit = theme.id.clone();
                            view! {
                                <button class="chip" class:on-air=move || on_air.get() == lit
                                    on:click=move |_| link::send(json!({"type": "theme.set", "theme": id}))>
                                    {theme.name}
                                </button>
                            }
                        }
                    </For>
                </div>
            </section>
        </Show>
    }
}

/// The slideshows used in scenes (FB-47), in scene, screen and layer
/// order, as a playlist: the one on air in red. The one picked (on this
/// remote; until then the one on air, else the first) shows Prev,
/// Play/Pause and Next and its slides from top to bottom, to tap.
#[component]
fn Slideshows() -> impl IntoView {
    let link = link();
    let shows = Memo::new(move |_| link.status.with(|s| s.slideshows_in_scenes()));
    let chosen = RwSignal::new(None::<String>);
    let selected = Memo::new(move |_| {
        shows.with(|shows| {
            chosen
                .get()
                .and_then(|id| shows.iter().find(|s| s.id == id))
                .or_else(|| shows.iter().find(|s| s.on_air))
                .or_else(|| shows.first())
                .cloned()
        })
    });
    let selected_id = Memo::new(move |_| selected.with(|s| s.as_ref().map(|s| s.id.clone())));
    let heading = move || {
        selected.with(|s| {
            let mut h = "SLIDESHOWS".to_owned();
            if let Some(show) = s {
                h.push_str(" · ");
                h.push_str(&show.name);
                let at = position(show.slide, show.slides.len());
                if !at.is_empty() {
                    h.push_str(" · ");
                    h.push_str(&at);
                }
            }
            h
        })
    };
    view! {
        <section class="slideshows">
            <h2>{heading}</h2>
            <Show
                when=move || !shows.with(Vec::is_empty)
                fallback=|| view! { <p class="empty">"No slideshow in a scene yet."</p> }
            >
                <ol class="playlist">
                    <For each=move || shows.get() key=|s| (s.id.clone(), s.name.clone(), s.slides.len()) let:show>
                        {
                            let (mine, lit, pick) = (show.id.clone(), show.id.clone(), show.id.clone());
                            view! {
                                <li>
                                    <button
                                        class:selected=move || selected_id.with(|s| s.as_deref() == Some(mine.as_str()))
                                        class:on-air=move || shows.with(|all| all.iter().any(|s| s.id == lit && s.on_air))
                                        on:click=move |_| chosen.set(Some(pick.clone()))
                                    >
                                        <span>{show.name}</span>
                                        <span class="abbrev">{show.slides.len()}</span>
                                    </button>
                                </li>
                            }
                        }
                    </For>
                </ol>
                <SlideshowControls selected/>
                <SlideThumbs selected/>
            </Show>
        </section>
    }
}

/// Prev, Play/Pause and Next for the picked slideshow only.
#[component]
fn SlideshowControls(selected: Memo<Option<crate::status::Slideshow>>) -> impl IntoView {
    let id = move || selected.with(|s| s.as_ref().map(|s| s.id.clone()).unwrap_or_default());
    let playing = move || selected.with(|s| s.as_ref().is_some_and(|s| s.playing));
    view! {
        <div class="row stepper">
            <button on:click=move |_| link::send(json!({"type": "slideshow.previous", "source": id()}))>"◀ Prev"</button>
            <button class:running=playing on:click=move |_| {
                let kind = if playing() { "slideshow.pause" } else { "slideshow.play" };
                link::send(json!({"type": kind, "source": id()}));
            }>{move || if playing() { "Pause" } else { "Play" }}</button>
            <button class="next" on:click=move |_| link::send(json!({"type": "slideshow.next", "source": id()}))>"Next ▶"</button>
        </div>
    }
}

/// The picked slideshow's slides, top to bottom: a picture of each with its
/// name. The one shown is marked, red while the slideshow is on air; a tap
/// goes to it. Pictures load again only when their slide changes.
#[component]
fn SlideThumbs(selected: Memo<Option<crate::status::Slideshow>>) -> impl IntoView {
    let slides = Memo::new(move |_| {
        selected.with(|s| {
            s.as_ref()
                .map(|s| {
                    s.slides
                        .iter()
                        .enumerate()
                        .map(|(i, slide)| (s.id.clone(), i, slide.clone()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    let token = link::token();
    view! {
        <ol class="slides thumbs">
            <For
                each=move || slides.get()
                key=|(show, i, slide)| (show.clone(), *i, slide.id.clone(), slide.rev.clone(), slide.name.clone())
                let:entry
            >
                {
                    let (show, i, slide) = entry;
                    let mut src = format!(
                        "/api/v1/slideshows/{show}/slides/{}/thumbnail.jpg?w=480&v={}",
                        slide.id, slide.rev
                    );
                    if !token.is_empty() {
                        src.push_str("&token=");
                        src.push_str(&String::from(js_sys::encode_uri_component(&token)));
                    }
                    let shown = move || selected.with(|s| s.as_ref().is_some_and(|s| s.slide == Some(i)));
                    let on_air = move || selected.with(|s| s.as_ref().is_some_and(|s| s.on_air && s.slide == Some(i)));
                    let (source, target) = (show.clone(), slide.id.clone());
                    view! {
                        <li>
                            <button
                                class:current=shown
                                class:on-air=on_air
                                on:click=move |_| link::send(json!({"type": "slideshow.go_to", "source": source, "name": target}))
                            >
                                <img src=src alt="" loading="lazy" decoding="async"/>
                                <span class="head">
                                    <span class="label">{slide.name}</span>
                                    <span class="number">{i + 1}</span>
                                </span>
                            </button>
                        </li>
                    }
                }
            </For>
        </ol>
    }
}

#[component]
fn Timers() -> impl IntoView {
    let link = link();
    let timers = Memo::new(move |_| {
        link.status.with(|s| {
            s.timers
                .iter()
                .map(|t| (t.id.clone(), t.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    view! {
        <Show when=move || !timers.with(Vec::is_empty)>
            <section class="timers">
                <h2>"TIMERS"</h2>
                <For each=move || timers.get() key=|t| t.clone() let:t>
                    <TimerCard id=t.0 name=t.1/>
                </For>
            </section>
        </Show>
    }
}

#[component]
fn TimerCard(id: String, name: String) -> impl IntoView {
    let link = link();
    let find = id.clone();
    let timer = Memo::new(move |_| {
        link.status
            .with(|s| s.timers.iter().find(|t| t.id == find).cloned())
    });
    let running = move || timer.with(|t| t.as_ref().is_some_and(|t| t.running));
    let toggle = id.clone();
    let reset = id;
    view! {
        <div class="card timer" class:ended=move || timer.with(|t| t.as_ref().is_some_and(|t| t.ended))>
            <div class="what">
                <span class="name">{name}</span>
                <span class="time">{move || timer.with(|t| t.as_ref().map(|t| t.text.clone()).unwrap_or_default())}</span>
            </div>
            <div class="row">
                <button class:running=running on:click=move |_| {
                    let kind = if running() { "timer.stop" } else { "timer.start" };
                    link::send(json!({"type": kind, "timer": toggle}));
                }>{move || if running() { "Stop" } else { "Start" }}</button>
                <button on:click=move |_| link::send(json!({"type": "timer.reset", "timer": reset}))>"Reset"</button>
            </div>
        </div>
    }
}

#[component]
fn Messages() -> impl IntoView {
    let link = link();
    let messages = Memo::new(move |_| link.status.with(|s| s.messages.clone()));
    let on_air = Memo::new(move |_| link.status.with(|s| s.message.clone()));
    let text = RwSignal::new(String::new());
    let show = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let t = text.get_untracked();
        if !t.trim().is_empty() {
            link::send(json!({"type": "message.show_text", "text": t.trim()}));
        }
    };
    view! {
        <section class="messages">
            <h2>"STAGE MESSAGE"</h2>
            <Show when=move || on_air.with(Option::is_some)>
                <div class="card on-air-message">
                    <span>{move || on_air.get().unwrap_or_default()}</span>
                    <button class="clear" on:click=|_| link::send(json!({"type": "message.hide"}))>"Hide"</button>
                </div>
            </Show>
            <div class="chips">
                <For each=move || messages.get() key=|m| (m.id.clone(), m.name.clone(), m.on_air) let:m>
                    <button
                        class="chip"
                        class:on-air=m.on_air
                        title=m.text.clone()
                        on:click=move |_| {
                            let kind = if m.on_air { "message.hide" } else { "message.show" };
                            link::send(json!({"type": kind, "message": m.id}));
                        }
                    >{m.name.clone()}</button>
                </For>
            </div>
            <form class="row" on:submit=show>
                <input type="text" placeholder="Type a message" aria-label="Stage message"
                    prop:value=move || text.get()
                    on:input=move |ev| text.set(event_target_value(&ev))/>
                <button type="submit" class="show">"Show"</button>
            </form>
        </section>
    }
}
