//! The engine actor (ARCHITECTURE §5, M1-02/03/04). One thread owns the state.
//! It applies commands in order, keeps undo history for document edits,
//! autosaves for crash recovery, publishes an immutable [`Snapshot`] that
//! readers load without locking, and broadcasts [`Event`]s.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use arc_swap::ArcSwap;
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::apply::{CommandError, Reply, apply};
use crate::bible::{self, BibleLibrary, NoBibles};
use crate::clock;
use crate::command::{Command, Effect, Origin};
use crate::ids::TimerId;
use crate::live::LiveState;
use crate::model::Project;
use crate::outputs::{Outputs, apply_output};
use crate::persist::{self, Recovery};
use crate::playlist;
use crate::songs::{self, MemoryLibrary, SongLibrary};
use crate::timers;

/// How many document edits can be undone.
const UNDO_DEPTH: usize = 200;
/// Edits to the same thing within this window undo as one step (a drag).
const MERGE_WINDOW: Duration = Duration::from_millis(1000);
/// How often unsaved changes are written to the recovery file.
pub const AUTOSAVE_EVERY: Duration = Duration::from_secs(5);

/// Everything readers need, immutable. Load it with [`EngineHandle::snapshot`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, JsonSchema)]
pub struct Snapshot {
    /// Increases with every change.
    pub revision: u64,
    pub project: Project,
    pub live: LiveState,
    /// This Mac's outputs (not part of the project).
    pub outputs: Outputs,
    /// Where the project is saved, if anywhere.
    pub path: Option<PathBuf>,
    /// Unsaved changes.
    pub edited: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Increases with every change to the song or Bible library, so readers know
    /// when to search it again.
    pub library_revision: u64,
}

/// What happened, for the UI, API WebSocket and Companion feedback.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// A command changed the state; load the snapshot for the result.
    Changed {
        revision: u64,
        command: String,
        origin: Origin,
    },
    /// A command was refused.
    Failed {
        command: String,
        origin: Origin,
        error: CommandError,
    },
    /// The project was saved.
    Saved { path: PathBuf },
    /// A countdown reached zero. Without overrun it stopped at 0:00.
    TimerEnded { timer: TimerId, name: String },
}

/// File operations. They are not [`Command`]s because the API must not be
/// able to read or write arbitrary paths; the app sends these itself.
#[derive(Clone, Debug)]
pub enum FileOp {
    New(Box<Project>),
    Open(PathBuf),
    /// Saves to the current path, or to `Some(path)` ("Save As…").
    Save(Option<PathBuf>),
}

#[derive(Clone, Debug, Default)]
pub struct EngineConfig {
    /// Where unsaved changes are autosaved. `None`: no autosave (tests).
    pub recovery_dir: Option<PathBuf>,
    /// This Mac's outputs (`outputs.json`). `None`: not saved (tests).
    pub outputs_file: Option<PathBuf>,
    /// This Mac's song library. `None`: one in memory (tests).
    pub library: Option<Arc<dyn SongLibrary>>,
    /// This Mac's Bible library. `None`: no translations.
    pub bibles: Option<Arc<dyn BibleLibrary>>,
    /// This Mac's media folder (FB-42), set in Settings: recorded in saved
    /// files, and paths under another Mac's move here on open.
    pub media_folder: MediaFolder,
}

/// This Mac's media folder, shared with the app's Settings.
pub type MediaFolder = Arc<std::sync::RwLock<Option<PathBuf>>>;

enum Message {
    Command {
        // Boxed: a command can be large (an element's kind), the others small.
        command: Box<Command>,
        origin: Origin,
        reply: Option<Sender<Result<Reply, CommandError>>>,
    },
    File {
        op: FileOp,
        reply: Sender<Result<(), String>>,
    },
    Shutdown,
}

type Subscribers = Arc<Mutex<Vec<Sender<Event>>>>;

/// A cheap, cloneable way to talk to the engine.
#[derive(Clone)]
pub struct EngineHandle {
    tx: Sender<Message>,
    snapshot: Arc<ArcSwap<Snapshot>>,
    subscribers: Subscribers,
}

impl EngineHandle {
    /// Sends a command without waiting. Failures arrive as [`Event::Failed`].
    pub fn send(&self, command: Command, origin: Origin) {
        let _ = self.tx.send(Message::Command {
            command: Box::new(command),
            origin,
            reply: None,
        });
    }

    /// Sends a command and waits for the result.
    pub fn execute(&self, command: Command, origin: Origin) -> Result<Reply, CommandError> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        let stopped = || CommandError::Invalid {
            message: "the engine has stopped".into(),
        };
        self.tx
            .send(Message::Command {
                command: Box::new(command),
                origin,
                reply: Some(tx),
            })
            .map_err(|_| stopped())?;
        rx.recv().map_err(|_| stopped())?
    }

    /// Runs a file operation and waits for it.
    pub fn file(&self, op: FileOp) -> Result<(), String> {
        let (tx, rx) = crossbeam_channel::bounded(1);
        self.tx
            .send(Message::File { op, reply: tx })
            .map_err(|_| "the engine has stopped".to_owned())?;
        rx.recv().map_err(|_| "the engine has stopped".to_owned())?
    }

    /// The latest state. Lock-free; cheap enough to call every frame.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.load_full()
    }

    /// A stream of events from now on.
    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = crossbeam_channel::unbounded();
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tx);
        rx
    }
}

/// Owns the engine thread; dropping it saves recovery data and stops it.
pub struct Engine {
    handle: EngineHandle,
    thread: Option<JoinHandle<()>>,
}

impl Engine {
    pub fn start(project: Project, path: Option<PathBuf>, config: EngineConfig) -> Self {
        Self::start_with(project, path, false, config)
    }

    /// Starts from recovered unsaved changes: the project counts as edited.
    pub fn start_recovered(recovery: Recovery, config: EngineConfig) -> Self {
        Self::start_with(recovery.project, recovery.path, true, config)
    }

    fn start_with(
        mut project: Project,
        path: Option<PathBuf>,
        edited: bool,
        config: EngineConfig,
    ) -> Self {
        project.tidy();
        let (tx, rx) = crossbeam_channel::unbounded();
        let outputs = config
            .outputs_file
            .as_deref()
            .map(Outputs::load)
            .unwrap_or_default();
        let library = config
            .library
            .clone()
            .unwrap_or_else(|| Arc::new(MemoryLibrary::default()));
        let bibles = config.bibles.clone().unwrap_or_else(|| Arc::new(NoBibles));
        let state = State {
            project,
            live: LiveState::default(),
            outputs,
            library,
            bibles,
            library_revision: 0,
            path,
            revision: 0,
            edited,
            autosave_due: edited,
            undo: Vec::new(),
            redo: Vec::new(),
            last_merge: None,
            config,
        };
        let snapshot = Arc::new(ArcSwap::from_pointee(state.snapshot()));
        let subscribers: Subscribers = Arc::default();
        let handle = EngineHandle {
            tx,
            snapshot: Arc::clone(&snapshot),
            subscribers: Arc::clone(&subscribers),
        };
        let thread = std::thread::Builder::new()
            .name("phos-engine".into())
            .spawn(move || run(state, &rx, &snapshot, &subscribers))
            .ok();
        Self { handle, thread }
    }

    pub fn handle(&self) -> EngineHandle {
        self.handle.clone()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.handle.tx.send(Message::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct State {
    project: Project,
    live: LiveState,
    outputs: Outputs,
    library: Arc<dyn SongLibrary>,
    bibles: Arc<dyn BibleLibrary>,
    library_revision: u64,
    path: Option<PathBuf>,
    revision: u64,
    edited: bool,
    autosave_due: bool,
    undo: Vec<Project>,
    redo: Vec<Project>,
    /// The merge key and time of the last document edit.
    last_merge: Option<(String, Instant)>,
    config: EngineConfig,
}

impl State {
    fn snapshot(&self) -> Snapshot {
        Snapshot {
            revision: self.revision,
            project: self.project.clone(),
            live: self.live.clone(),
            outputs: self.outputs.clone(),
            path: self.path.clone(),
            edited: self.edited,
            can_undo: !self.undo.is_empty(),
            can_redo: !self.redo.is_empty(),
            library_revision: self.library_revision,
        }
    }

    fn handle(&mut self, command: &Command) -> Result<Reply, CommandError> {
        // Playlist steps select from the project's playlists (FB-13); the
        // edits go through the Document branch below.
        if command.uses_playlist() && command.effect() == Effect::Live {
            let (reply, presenting) = playlist::apply_step(
                &self.project,
                self.library.as_ref(),
                self.bibles.as_ref(),
                &mut self.live.lyrics,
                &mut self.live.bible,
                command,
                clock::now_ms(),
            )?;
            self.live.presenting = presenting;
            return Ok(reply);
        }
        if command.uses_songs() || command.uses_bible() {
            let reply = if command.uses_songs() {
                songs::apply_songs(
                    self.library.as_ref(),
                    &mut self.live.lyrics,
                    command,
                    clock::now_ms(),
                )?
            } else {
                bible::apply_bible(
                    self.bibles.as_ref(),
                    &mut self.live.bible,
                    command,
                    clock::now_ms(),
                )?
            };
            if command.effect() == Effect::Library {
                self.library_revision += 1;
            }
            if let Some(presenting) = command.presents() {
                self.live.presenting = presenting;
            }
            return Ok(reply);
        }
        match command.effect() {
            Effect::Library => Err(CommandError::Invalid {
                message: format!("{} needs a library", command.name()),
            }),
            Effect::History => {
                let (from, to) = match command {
                    Command::Undo => (&mut self.undo, &mut self.redo),
                    _ => (&mut self.redo, &mut self.undo),
                };
                let previous = from.pop().ok_or_else(|| CommandError::Invalid {
                    message: format!("nothing to {}", command.name()),
                })?;
                to.push(std::mem::replace(&mut self.project, previous));
                self.live.retain_valid(&self.project);
                playlist::resync(
                    &self.project,
                    self.bibles.as_ref(),
                    &mut self.live.bible,
                    clock::now_ms(),
                );
                self.last_merge = None;
                self.mark_edited();
                Ok(Reply::default())
            }
            Effect::Live => apply(&mut self.project, &mut self.live, command),
            Effect::Outputs => {
                let (reply, changed) =
                    apply_output(&mut self.outputs, &self.project, &mut self.live, command)?;
                if changed
                    && let Some(path) = &self.config.outputs_file
                    && let Err(e) = self.outputs.save(path)
                {
                    tracing_free_log(&format!("could not save the outputs: {e}"));
                }
                Ok(reply)
            }
            Effect::Document => {
                let mut project = self.project.clone();
                let mut live = self.live.clone();
                let reply = match command {
                    // FB-18: every edit on the same copy, kept only when
                    // all of them apply.
                    Command::Batch { commands } => {
                        let mut replies = Vec::with_capacity(commands.len());
                        for command in commands {
                            if command.effect() != Effect::Document
                                || command.uses_songs()
                                || command.uses_bible()
                                || matches!(command, Command::Batch { .. })
                            {
                                return Err(CommandError::Invalid {
                                    message: format!(
                                        "{} cannot be part of a batch",
                                        command.name()
                                    ),
                                });
                            }
                            replies.push(self.edit(&mut project, &mut live, command)?);
                        }
                        Reply {
                            replies,
                            ..Reply::default()
                        }
                    }
                    _ => self.edit(&mut project, &mut live, command)?,
                };
                let key = merge_key(command);
                let now = Instant::now();
                let merges = matches!(
                    (&key, &self.last_merge),
                    (Some(k), Some((last, at))) if k == last && now.duration_since(*at) < MERGE_WINDOW
                );
                if !merges {
                    self.undo
                        .push(std::mem::replace(&mut self.project, project));
                    if self.undo.len() > UNDO_DEPTH {
                        self.undo.remove(0);
                    }
                } else {
                    self.project = project;
                }
                self.last_merge = key.map(|k| (k, now));
                self.live = live;
                self.redo.clear();
                self.mark_edited();
                Ok(reply)
            }
        }
    }

    /// Applies one project edit to `project` and `live` (copies).
    fn edit(
        &self,
        project: &mut Project,
        live: &mut LiveState,
        command: &Command,
    ) -> Result<Reply, CommandError> {
        if !command.uses_playlist() {
            return apply(project, live, command);
        }
        let reply = playlist::apply_edit(
            project,
            self.library.as_ref(),
            self.bibles.as_ref(),
            &live.bible,
            command,
        )?;
        playlist::resync(
            project,
            self.bibles.as_ref(),
            &mut live.bible,
            clock::now_ms(),
        );
        Ok(reply)
    }

    fn media_folder(&self) -> Option<PathBuf> {
        self.config
            .media_folder
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn mark_edited(&mut self) {
        self.edited = true;
        self.autosave_due = true;
    }

    fn file(&mut self, op: FileOp) -> Result<Option<Event>, String> {
        match op {
            FileOp::New(project) => {
                self.replace(*project, None);
                Ok(None)
            }
            FileOp::Open(path) => {
                let folder = self.media_folder();
                let project = persist::load_on_this_mac(&path, folder.as_deref())
                    .map_err(|e| e.to_string())?;
                self.replace(project, Some(path));
                Ok(None)
            }
            FileOp::Save(path) => {
                let path = path
                    .or_else(|| self.path.clone())
                    .ok_or("choose where to save the project first")?;
                // A `.probs` file from before the rename is saved as `.phos` (FB-59).
                let path = persist::save_path(&path);
                let folder = self.media_folder();
                persist::save_on_this_mac(&path, &self.project, folder.as_deref())
                    .map_err(|e| e.to_string())?;
                self.path = Some(path.clone());
                self.edited = false;
                self.autosave_due = false;
                self.discard_recovery();
                Ok(Some(Event::Saved { path }))
            }
        }
    }

    fn replace(&mut self, project: Project, path: Option<PathBuf>) {
        self.project = project;
        self.path = path;
        // Songs and Bibles are not part of a project: lyrics and verses
        // stay as they are.
        self.live = LiveState {
            lyrics: std::mem::take(&mut self.live.lyrics),
            bible: std::mem::take(&mut self.live.bible),
            presenting: self.live.presenting,
            ..LiveState::default()
        };
        self.undo.clear();
        self.redo.clear();
        self.last_merge = None;
        self.edited = false;
        self.autosave_due = false;
        self.discard_recovery();
    }

    fn autosave(&mut self) {
        if !self.autosave_due {
            return;
        }
        self.autosave_due = false;
        let Some(dir) = &self.config.recovery_dir else {
            return;
        };
        let recovery = Recovery {
            path: self.path.clone(),
            project: self.project.clone(),
        };
        if let Err(e) = persist::write_json(&Recovery::file(dir), &recovery) {
            tracing_free_log(&format!("autosave failed: {e}"));
        }
    }

    fn discard_recovery(&self) {
        if let Some(dir) = &self.config.recovery_dir {
            Recovery::discard(dir);
        }
    }
}

/// `phos-core` has no logging dependency; failures of the background
/// autosave go to stderr, which the app's log captures.
pub(crate) fn tracing_free_log(message: &str) {
    eprintln!("phos-engine: {message}");
}

/// Repeated edits of the same thing (dragging a slider) undo as one step.
fn merge_key(command: &Command) -> Option<String> {
    match command {
        Command::ItemUpdate { item, .. } => Some(format!("item.update {item}")),
        Command::ItemSetOverride { item, key, .. } => Some(format!("item.override {item} {key}")),
        Command::SourceSetProp { source, key, .. } => {
            Some(format!("source.prop {} {key}", source.0))
        }
        Command::ScreenUpdate { screen, .. } => Some(format!("screen.update {}", screen.0)),
        Command::SourceSetSound { source, .. } => Some(format!("source.sound {}", source.0)),
        Command::ProjectUpdate { .. } => Some("project.update".into()),
        // Dragging several layers at once (FB-18) merges like one.
        Command::Batch { commands } if !commands.is_empty() => commands
            .iter()
            .map(merge_key)
            .collect::<Option<Vec<_>>>()
            .map(|keys| format!("batch {}", keys.join("|"))),
        _ => None,
    }
}

fn run(
    mut state: State,
    rx: &Receiver<Message>,
    snapshot: &ArcSwap<Snapshot>,
    subscribers: &Mutex<Vec<Sender<Event>>>,
) {
    let broadcast = |event: Event| {
        subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|s| s.send(event.clone()).is_ok());
    };
    let mut next_autosave = Instant::now() + AUTOSAVE_EVERY;
    loop {
        let now = Instant::now();
        let now_ms = clock::now_ms();
        // Wake for the autosave, or when a countdown reaches zero.
        let deadline = timers::next_end_ms(&state.project, &state.live, now_ms)
            .map(|end| now + Duration::from_millis(end.saturating_sub(now_ms)))
            .map_or(next_autosave, |end| end.min(next_autosave));
        let message = match rx.recv_timeout(deadline.saturating_duration_since(now)) {
            Ok(message) => message,
            Err(RecvTimeoutError::Timeout) => {
                let ended = timers::end_timers(&state.project, &mut state.live, clock::now_ms());
                if !ended.is_empty() {
                    state.revision += 1;
                    snapshot.store(Arc::new(state.snapshot()));
                    broadcast(Event::Changed {
                        revision: state.revision,
                        command: "timer.ended".into(),
                        origin: Origin::Internal,
                    });
                    for id in ended {
                        let name = state
                            .project
                            .timers
                            .get(&id)
                            .map(|t| t.name.clone())
                            .unwrap_or_default();
                        broadcast(Event::TimerEnded { timer: id, name });
                    }
                }
                if Instant::now() >= next_autosave {
                    state.autosave();
                    next_autosave = Instant::now() + AUTOSAVE_EVERY;
                }
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => break,
        };
        match message {
            Message::Command {
                command,
                origin,
                reply,
            } => {
                let name = command.name();
                let result = state.handle(&command);
                match &result {
                    Ok(_) => {
                        state.revision += 1;
                        snapshot.store(Arc::new(state.snapshot()));
                        broadcast(Event::Changed {
                            revision: state.revision,
                            command: name,
                            origin,
                        });
                    }
                    Err(error) => broadcast(Event::Failed {
                        command: name,
                        origin,
                        error: error.clone(),
                    }),
                }
                if let Some(reply) = reply {
                    let _ = reply.send(result);
                }
            }
            Message::File { op, reply } => {
                let result = state.file(op);
                if result.is_ok() {
                    state.revision += 1;
                    snapshot.store(Arc::new(state.snapshot()));
                    broadcast(Event::Changed {
                        revision: state.revision,
                        command: "file".into(),
                        origin: Origin::Ui,
                    });
                }
                let _ = reply.send(result.map(|event| {
                    if let Some(event) = event {
                        broadcast(event);
                    }
                }));
            }
            Message::Shutdown => break,
        }
    }
    // Unsaved changes survive quitting and crashes alike; the next launch
    // offers to restore them.
    state.autosave();
}

/// The recovery directory under an app-support directory.
pub fn recovery_dir(app_support: &Path) -> PathBuf {
    app_support.join("Recovery")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine() -> Engine {
        Engine::start(Project::default(), None, EngineConfig::default())
    }

    fn cmd(json: &str) -> Command {
        serde_json::from_str(json).expect("valid command JSON")
    }

    #[test]
    fn commands_publish_snapshots_and_events() {
        let engine = engine();
        let h = engine.handle();
        let events = h.subscribe();
        let reply = h
            .execute(
                cmd(r#"{"type":"screen.create","name":"Wall"}"#),
                Origin::Api,
            )
            .unwrap();
        assert!(reply.created.is_some());
        let snap = h.snapshot();
        assert_eq!(snap.revision, 1);
        assert_eq!(snap.project.screens[0].name, "Wall");
        assert!(snap.edited && snap.can_undo);
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(1)),
            Ok(Event::Changed { revision: 1, ref command, origin: Origin::Api }) if command == "screen.create"
        ));

        let err = h
            .execute(cmd(r#"{"type":"scene.delete","scene":"nope"}"#), Origin::Ui)
            .unwrap_err();
        assert!(matches!(err, CommandError::NotFound { .. }));
        assert!(matches!(
            events.recv_timeout(Duration::from_secs(1)),
            Ok(Event::Failed { .. })
        ));
        assert_eq!(h.snapshot().revision, 1, "a failure changes nothing");
    }

    /// FB-18: a batch applies all its edits as one undo step, or none.
    #[test]
    fn a_batch_is_one_undo_step_or_nothing() {
        let engine = engine();
        let h = engine.handle();
        h.execute(cmd(r#"{"type":"screen.create","name":"Wall"}"#), Origin::Ui)
            .unwrap();
        let reply = h
            .execute(
                cmd(r#"{"type":"batch","commands":[
                    {"type":"scene.create","name":"A"},
                    {"type":"scene.create","name":"B"},
                    {"type":"scene.create","name":"C"}]}"#),
                Origin::Ui,
            )
            .unwrap();
        assert_eq!(reply.replies.len(), 3);
        assert!(reply.replies.iter().all(|r| r.created.is_some()));
        assert_eq!(h.snapshot().project.scenes.len(), 3);

        // One failing command (an unknown scene) keeps all three.
        let revision = h.snapshot().revision;
        let err = h.execute(
            cmd(r#"{"type":"batch","commands":[
                {"type":"scene.delete","scene":"A"},
                {"type":"scene.delete","scene":"nope"}]}"#),
            Origin::Ui,
        );
        assert!(err.is_err());
        assert_eq!(h.snapshot().project.scenes.len(), 3);
        assert_eq!(h.snapshot().revision, revision);

        // Live commands do not belong in a batch.
        assert!(
            h.execute(
                cmd(r#"{"type":"batch","commands":[{"type":"scene.take","scene":"A","screen":"Wall"}]}"#),
                Origin::Ui,
            )
            .is_err()
        );

        h.execute(
            cmd(r#"{"type":"batch","commands":[
                {"type":"scene.delete","scene":"A"},
                {"type":"scene.delete","scene":"B"}]}"#),
            Origin::Ui,
        )
        .unwrap();
        assert_eq!(h.snapshot().project.scenes.len(), 1);
        h.execute(Command::Undo, Origin::Ui).unwrap();
        assert_eq!(
            h.snapshot().project.scenes.len(),
            3,
            "one undo brings both back"
        );
        h.execute(Command::Undo, Origin::Ui).unwrap();
        assert!(
            h.snapshot().project.scenes.is_empty(),
            "the first batch was one step too"
        );
    }

    /// FB-13: playlist edits are document edits (undo), steps are live.
    #[test]
    fn playlist_edits_undo_and_steps_select() {
        let engine = engine();
        let h = engine.handle();
        h.execute(
            cmd(r#"{"type":"song.create","song":{"title":"Opening","sections":[{"label":"Verse","slides":["a"]}]}}"#),
            Origin::Ui,
        )
        .unwrap();
        h.execute(
            cmd(r#"{"type":"playlist.add_song","song":"Opening"}"#),
            Origin::Api,
        )
        .unwrap();
        let snap = h.snapshot();
        assert_eq!(snap.project.playlists.songs[0].title, "Opening");
        assert!(snap.edited && snap.can_undo);

        h.execute(cmd(r#"{"type":"playlist.next"}"#), Origin::Api)
            .unwrap();
        let snap = h.snapshot();
        assert_eq!(
            snap.live.lyrics.entry,
            Some(snap.project.playlists.songs[0].id)
        );
        assert_eq!(snap.live.presenting, crate::command::Presenting::Lyrics);

        h.execute(cmd(r#"{"type":"undo"}"#), Origin::Ui).unwrap();
        assert!(h.snapshot().project.playlists.songs.is_empty());
    }

    #[test]
    fn document_edits_undo_and_redo_but_live_actions_do_not() {
        let engine = engine();
        let h = engine.handle();
        h.execute(cmd(r#"{"type":"screen.create","name":"Wall"}"#), Origin::Ui)
            .unwrap();
        h.execute(cmd(r#"{"type":"scene.create","name":"A"}"#), Origin::Ui)
            .unwrap();
        h.execute(cmd(r#"{"type":"scene.take","scene":"A"}"#), Origin::Ui)
            .unwrap();
        let wall = h.snapshot().project.screens[0].id;
        assert!(h.snapshot().live.screen(wall).program.is_some());

        // Undo skips the take and removes the scene, which also clears it
        // from program.
        h.execute(Command::Undo, Origin::Ui).unwrap();
        let snap = h.snapshot();
        assert!(snap.project.scenes.is_empty());
        assert_eq!(snap.live.screen(wall).program, None);
        assert!(snap.can_redo);

        h.execute(Command::Redo, Origin::Ui).unwrap();
        assert_eq!(h.snapshot().project.scenes.len(), 1);
        h.execute(Command::Undo, Origin::Ui).unwrap();
        h.execute(Command::Undo, Origin::Ui).unwrap();
        assert!(h.snapshot().project.screens.is_empty());
        assert!(h.execute(Command::Undo, Origin::Ui).is_err());
    }

    #[test]
    fn songs_go_to_the_library_and_lyrics_are_live_not_undone() {
        let engine = engine();
        let h = engine.handle();
        let reply = h
            .execute(
                cmd(r#"{"type":"song.create","song":{"title":"Morning Song","sections":[{"label":"Verse 1","slides":["one","two"]}]}}"#),
                Origin::Api,
            )
            .unwrap();
        assert!(reply.created.is_some());
        let snap = h.snapshot();
        assert_eq!(snap.library_revision, 1);
        assert!(
            !snap.edited && !snap.can_undo,
            "the library is not the project"
        );
        for json in [
            r#"{"type":"lyrics.select_song","song":"morning song"}"#,
            r#"{"type":"lyrics.next"}"#,
            r#"{"type":"lyrics.next"}"#,
        ] {
            h.execute(cmd(json), Origin::Api).unwrap();
        }
        let snap = h.snapshot();
        assert_eq!(snap.live.lyrics.text().current.as_deref(), Some("two"));
        assert_eq!(snap.library_revision, 1);
        assert!(!snap.can_undo);
    }

    #[test]
    fn a_countdown_ends_by_itself_and_reports_it() {
        let engine = engine();
        let h = engine.handle();
        h.execute(
            cmd(r#"{"type":"timer.create","name":"Walk-in","kind":{"type":"countdown","seconds":1}}"#),
            Origin::Api,
        )
        .unwrap();
        let events = h.subscribe();
        h.execute(
            cmd(r#"{"type":"timer.start","timer":"walk-in"}"#),
            Origin::Api,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        let ended = loop {
            match events.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(Event::TimerEnded { name, .. }) => break name,
                Ok(_) => continue,
                Err(e) => panic!("no timer_ended event: {e}"),
            }
        };
        assert_eq!(ended, "Walk-in");
        let snap = h.snapshot();
        let (id, def) = snap.project.timers.first().unwrap();
        let state = snap.live.timer(*id);
        assert!(state.ended && !state.running, "stopped at 0:00");
        let reading = timers::read(def, &state, clock::now_ms(), 0);
        assert_eq!(reading.seconds(), 0);
    }

    #[test]
    fn a_drag_undoes_as_one_step() {
        let engine = engine();
        let h = engine.handle();
        h.execute(cmd(r#"{"type":"screen.create","name":"Wall"}"#), Origin::Ui)
            .unwrap();
        for width in [100, 200, 300] {
            let json = format!(r#"{{"type":"screen.update","screen":"Wall","width":{width}}}"#);
            h.execute(cmd(&json), Origin::Ui).unwrap();
        }
        assert_eq!(h.snapshot().project.screens[0].canvas.width, 300);
        h.execute(Command::Undo, Origin::Ui).unwrap();
        assert_eq!(h.snapshot().project.screens[0].canvas.width, 1920);
    }

    #[test]
    fn save_open_and_recovery() {
        let dir = std::env::temp_dir().join(format!("phos-engine-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = EngineConfig {
            recovery_dir: Some(dir.join("Recovery")),
            outputs_file: None,
            library: None,
            bibles: None,
            media_folder: MediaFolder::default(),
        };
        let path = dir.join("Sunday.phos");
        {
            let engine = Engine::start(Project::default(), None, config.clone());
            let h = engine.handle();
            assert!(h.file(FileOp::Save(None)).is_err(), "no path yet");
            h.execute(cmd(r#"{"type":"scene.create","name":"A"}"#), Origin::Ui)
                .unwrap();
            h.file(FileOp::Save(Some(path.clone()))).unwrap();
            assert!(!h.snapshot().edited);
            h.execute(cmd(r#"{"type":"scene.create","name":"B"}"#), Origin::Ui)
                .unwrap();
            // Quitting with unsaved changes leaves a recovery file.
        }
        let recovery = Recovery::find(&dir.join("Recovery")).expect("recovery written on exit");
        assert_eq!(recovery.path.as_deref(), Some(path.as_path()));
        assert_eq!(recovery.project.scenes.len(), 2);

        let engine = Engine::start_recovered(recovery, config.clone());
        let h = engine.handle();
        assert!(h.snapshot().edited);
        h.file(FileOp::Open(path.clone())).unwrap();
        let snap = h.snapshot();
        assert_eq!(snap.project.scenes.len(), 1, "the saved file");
        assert!(!snap.edited && !snap.can_undo);
        assert!(
            Recovery::find(&dir.join("Recovery")).is_none(),
            "opening discards it"
        );
        drop(engine);

        // A ProBS file opens, and saving it writes a .phos file next to it (FB-59).
        let legacy = dir.join("Old.probs");
        std::fs::copy(&path, &legacy).unwrap();
        let engine = Engine::start(Project::default(), None, config);
        let h = engine.handle();
        h.file(FileOp::Open(legacy.clone())).unwrap();
        assert_eq!(h.snapshot().project.scenes.len(), 1);
        h.file(FileOp::Save(None)).unwrap();
        assert_eq!(
            h.snapshot().path.as_deref(),
            Some(dir.join("Old.phos").as_path())
        );
        assert!(dir.join("Old.phos").exists() && legacy.exists());
        drop(engine);
        let _ = std::fs::remove_dir_all(dir);
    }
}
