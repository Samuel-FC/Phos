//! The remote's page: scenes and Transition All, themes, Lyrics and Bible
//! as two tabs (each with its playlist and slides to tap), slideshows,
//! timers and stage messages. On an iPad two columns: scenes, timers and messages left, the
//! tabs right. On a phone one, with the tabs before timers (`style.css`).

use leptos::prelude::*;
use serde_json::json;

use crate::link::{self, Link, LinkState};
use crate::status::{Entry, Scene, SceneState, Slide, position};

#[component]
pub fn App() -> impl IntoView {
    let link = link::start();
    provide_context(link);
    view! {
        <main class="remote">
            <Header/>
            <Show when=move || link.state.get() == LinkState::Unauthorized>
                <TokenPrompt/>
            </Show>
            <div class="columns">
                <div class="column">
                    <Scenes/>
                    // FB-37: in Direct mode a tap already goes live.
                    <Show when=move || link.status.with(|s| s.studio())>
                        <button class="transition" on:click=|_| link::send(json!({"type": "transition.all"}))>
                            "TRANSITION ALL"
                        </button>
                    </Show>
                    <Streams/>
                    <Themes/>
                    <Slideshows/>
                    <Timers/>
                    <Messages/>
                </div>
                <div class="column">
                    <Texts/>
                </div>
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
            <h1>"ProBS Remote"</h1>
            <span class=move || format!("link {}", state().0)>{move || state().1}</span>
        </header>
    }
}

#[component]
fn TokenPrompt() -> impl IntoView {
    let token = RwSignal::new(link::token());
    let submit = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        link::set_token(&token.get_untracked());
    };
    view! {
        <form class="card token" on:submit=submit>
            <label for="token">"This ProBS requires a token. Copy it from Settings → Remote control."</label>
            <div class="row">
                <input id="token" type="password" autocomplete="off" autocapitalize="off" spellcheck="false"
                    prop:value=move || token.get()
                    on:input=move |ev| token.set(event_target_value(&ev))/>
                <button type="submit" class="primary">"Connect"</button>
            </div>
        </form>
    }
}

#[component]
fn Scenes() -> impl IntoView {
    let link = link();
    let groups = Memo::new(move |_| link.status.with(|s| s.scene_groups()));
    view! {
        <section class="scenes-part">
            <h2>"SCENES"</h2>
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

/// Lyrics or Bible: the remote stays on the tab tapped; until one is, it
/// shows what the Mac presents. A red dot marks a tab that is on air.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pane {
    Lyrics,
    Bible,
}

#[component]
fn Texts() -> impl IntoView {
    let link = link();
    let chosen = RwSignal::new(None::<Pane>);
    let presenting = Memo::new(move |_| {
        link.status.with(|s| {
            if s.presenting == "bible" {
                Pane::Bible
            } else {
                Pane::Lyrics
            }
        })
    });
    let pane = move || chosen.get().unwrap_or_else(|| presenting.get());
    // Anything of it on screen, also when another song or passage is
    // selected.
    let on_air = move |p: Pane| {
        link.status.with(|s| match p {
            Pane::Lyrics => s.lyrics.current.is_some(),
            Pane::Bible => s.bible.current.is_some(),
        })
    };
    let tab = move |p: Pane, label: &'static str, icon: &'static str| {
        view! {
            <button
                role="tab"
                class:active=move || pane() == p
                aria-selected=move || (pane() == p).to_string()
                on:click=move |_| chosen.set(Some(p))
            >
                <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true">
                    <path fill="currentColor" d=icon/>
                </svg>
                {label}
                <Show when=move || on_air(p)>
                    <span class="dot" title="On air"></span>
                </Show>
            </button>
        }
    };
    view! {
        <section class="texts">
            <div class="tabs" role="tablist">
                {tab(Pane::Lyrics, "Lyrics", MUSIC_NOTE)}
                {tab(Pane::Bible, "Bible", BOOK)}
            </div>
            <Show when=move || pane() == Pane::Lyrics fallback=|| view! { <Bible/> }>
                <Lyrics/>
            </Show>
        </section>
    }
}

/// Two eighth notes.
const MUSIC_NOTE: &str = "M9 18.5a3 3 0 1 1-2-2.83V5l11-2v11.5a3 3 0 1 1-2-2.83V7.2l-7 1.27v10.03z";
/// A closed book with a cross.
const BOOK: &str = "M6 2h12a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2zm5 3v3H8v2h3v7h2v-7h3V8h-3V5h-2z";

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

/// The livestreams (L-03), when this Mac has any: each one's state and
/// Start; Stop asks once more, as ending a stream cannot be undone.
#[component]
fn Streams() -> impl IntoView {
    let link = link();
    let streams = Memo::new(move |_| link.status.with(|s| s.streams.clone()));
    let confirming = RwSignal::new(false);
    let any_running = move || streams.with(|s| s.iter().any(|s| s.streaming));
    view! {
        <Show when=move || !streams.with(Vec::is_empty)>
            <section class="streams">
                <h2>"LIVESTREAM"</h2>
                <div class="card stream">
                    <For each=move || streams.get() key=|s| (s.id.clone(), s.streaming, s.report.clone().map(|r| r.state)) let:stream>
                        <div class="what">
                            <span class="name">{stream.name.clone()}</span>
                            <span class=format!("state {}", stream.state().1)
                                title=stream.report.clone().map(|r| r.error).unwrap_or_default()>
                                {stream.state().0}
                            </span>
                        </div>
                    </For>
                    <Show
                        when=any_running
                        fallback=|| view! {
                            <button class="go-live" on:click=|_| link::send(json!({"type": "stream.start"}))>
                                "● GO LIVE"
                            </button>
                        }>
                        <Show
                            when=move || confirming.get()
                            fallback=move || view! {
                                <button on:click=move |_| confirming.set(true)>"Stop stream"</button>
                            }>
                            <p class="ask">"Stop the livestream? Viewers see it end."</p>
                            <div class="row">
                                <button on:click=move |_| confirming.set(false)>"Cancel"</button>
                                <button class="stop" on:click=move |_| {
                                    confirming.set(false);
                                    link::send(json!({"type": "stream.stop"}));
                                }>"Stop the livestream"</button>
                            </div>
                        </Show>
                    </Show>
                </div>
            </section>
        </Show>
    }
}

/// Each slideshow (FB-10): previous, play or pause, next, and its slides to
/// tap; the one shown is lit while the slideshow is on air.
#[component]
fn Slideshows() -> impl IntoView {
    let link = link();
    let shows = Memo::new(move |_| {
        link.status.with(|s| {
            s.slideshows
                .iter()
                .map(|show| (show.id.clone(), show.name.clone()))
                .collect::<Vec<_>>()
        })
    });
    view! {
        <Show when=move || !shows.with(Vec::is_empty)>
            <section class="slideshows">
                <h2>"SLIDESHOWS"</h2>
                <For each=move || shows.get() key=|s| s.clone() let:s>
                    <SlideshowCard id=s.0 name=s.1/>
                </For>
            </section>
        </Show>
    }
}

#[component]
fn SlideshowCard(id: String, name: String) -> impl IntoView {
    let link = link();
    let find = id.clone();
    let show = Memo::new(move |_| {
        link.status
            .with(|s| s.slideshows.iter().find(|show| show.id == find).cloned())
    });
    let playing = move || show.with(|s| s.as_ref().is_some_and(|s| s.playing));
    let (previous, toggle, next) = (id.clone(), id.clone(), id.clone());
    let slides = Memo::new(move |_| {
        show.with(|s| {
            s.as_ref()
                .map(|s| {
                    s.slides
                        .iter()
                        .map(|sl| sl.name.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    view! {
        <div class="card slideshow" class:on-air=move || show.with(|s| s.as_ref().is_some_and(|s| s.on_air))>
            <div class="what">
                <span class="name">{name}</span>
                <span class="shown">
                    {move || show.with(|s| {
                        s.as_ref()
                            .and_then(|s| s.slide.and_then(|i| s.slides.get(i)).map(|sl| sl.name.clone()))
                            .unwrap_or_default()
                    })}
                </span>
            </div>
            <div class="row">
                <button on:click=move |_| link::send(json!({"type": "slideshow.previous", "source": previous}))>"◀ Prev"</button>
                <button class:running=playing on:click=move |_| {
                    let kind = if playing() { "slideshow.pause" } else { "slideshow.play" };
                    link::send(json!({"type": kind, "source": toggle}));
                }>{move || if playing() { "Pause" } else { "Play" }}</button>
                <button class="next" on:click=move |_| link::send(json!({"type": "slideshow.next", "source": next}))>"Next ▶"</button>
            </div>
            <div class="chips">
                {move || {
                    slides
                        .get()
                        .into_iter()
                        .enumerate()
                        .map(|(i, slide)| {
                            let source = id.clone();
                            let shown = move || show.with(|s| s.as_ref().is_some_and(|s| s.slide == Some(i)));
                            let tap = slide.clone();
                            view! {
                                <button class="chip" class:on-air=shown
                                    on:click=move |_| link::send(json!({"type": "slideshow.go_to", "source": source, "name": tap}))>
                                    {slide}
                                </button>
                            }
                        })
                        .collect_view()
                }}
            </div>
        </div>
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
