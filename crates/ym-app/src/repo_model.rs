//! Per-repository state entity: snapshot loading, fetching, actions.
//!
//! Shared contract between the workspace (owns/creates models, drives fetch
//! scheduling and the watcher) and the graph view / details panel (read the
//! snapshot, request details/diffs, run actions).
//!
//! All git work runs on the background executor. Results from stale loads are
//! dropped via `load_generation`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use ym_core::*;
use ym_git::watcher::{ChangeKind, RepoWatcher};
use ym_git::{GitAction, Repo};

use crate::settings::Settings;

#[derive(Clone, Debug, PartialEq)]
pub enum LoadState {
    /// Never loaded yet.
    Initial,
    Loading,
    Loaded,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum FetchState {
    Idle,
    Fetching(Option<FetchProgress>),
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ActionState {
    Idle,
    Running { title: String },
    Failed { title: String, message: String },
}

/// Why an action failed: git's full message, and whether it stopped on
/// merge conflicts (the repository is then mid-operation).
#[derive(Clone, Debug, PartialEq)]
pub struct ActionFailure {
    pub message: String,
    pub conflict: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RepoEvent {
    /// `snapshot` was replaced with different content.
    SnapshotChanged,
    LoadStateChanged,
    FetchStateChanged,
    ActionStateChanged,
}

pub struct RepoModel {
    pub repo: Repo,
    pub name: SharedString,
    pub snapshot: Option<Arc<RepoSnapshot>>,
    pub load: LoadState,
    pub fetch: FetchState,
    pub last_fetched: Option<Instant>,
    pub action: ActionState,
    pub log_options: LogOptions,
    load_generation: u64,
    _settings_sub: Subscription,
    /// File watcher (see [`Self::start_watching`]); muted while our own
    /// actions/fetches run.
    watcher: Option<Arc<RepoWatcher>>,
    _watch_task: Option<Task<()>>,
    /// A refresh was requested while a load was in flight.
    refresh_pending: bool,
}

/// Debounce for file watcher events.
pub const WATCH_DEBOUNCE: Duration = Duration::from_millis(750);
/// Watcher events are ignored this long after our own git commands finish.
const MUTE_GRACE: Duration = Duration::from_millis(1500);

impl EventEmitter<RepoEvent> for RepoModel {}

impl RepoModel {
    /// Open with `Repo::open(path)` first (fails for non-repos), then create the entity.
    pub fn new(repo: Repo, name: Option<String>, cx: &mut Context<Self>) -> Self {
        let name = name
            .or_else(|| {
                repo.root()
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .unwrap_or_else(|| repo.root().display().to_string());
        let log_options = Self::log_options_from(Settings::get(cx), repo.root(), None);
        let settings_sub = cx.observe_global::<Settings>(|this, cx| {
            let opts = Self::log_options_from(
                Settings::get(cx),
                this.repo.root(),
                Some(&this.log_options),
            );
            if opts != this.log_options {
                this.log_options = opts;
                this.refresh(cx);
            }
        });
        Self {
            repo,
            name: name.into(),
            snapshot: None,
            load: LoadState::Initial,
            fetch: FetchState::Idle,
            last_fetched: None,
            action: ActionState::Idle,
            log_options,
            load_generation: 0,
            _settings_sub: settings_sub,
            watcher: None,
            _watch_task: None,
            refresh_pending: false,
        }
    }

    pub fn root(&self) -> PathBuf {
        self.repo.root().to_path_buf()
    }

    fn log_options_from(
        settings: &Settings,
        root: &std::path::Path,
        current: Option<&LogOptions>,
    ) -> LogOptions {
        let g = &settings.graph;
        LogOptions {
            // Keep any "load more" growth.
            max_count: current.map_or(g.initial_load_commits, |c| {
                c.max_count.max(g.initial_load_commits)
            }),
            order: g.order,
            first_parent_only: g.first_parent_only,
            branches: current.map(|c| c.branches.clone()).unwrap_or_default(),
            patterns: settings.ref_patterns_for(root),
            include_remotes: g.show_remote_branches,
            include_tags: g.show_tags,
            include_stashes: g.show_stashes,
            include_uncommitted: g.show_uncommitted_changes,
            include_untracked: g.show_untracked_files,
            hidden_remotes: current
                .map(|c| c.hidden_remotes.clone())
                .unwrap_or_default(),
            show_remote_heads: false,
        }
    }

    pub fn set_branch_filter(&mut self, filter: BranchFilter, cx: &mut Context<Self>) {
        if self.log_options.branches != filter {
            self.log_options.branches = filter;
            self.refresh(cx);
        }
    }

    /// Reload the snapshot in the background. The previous snapshot stays
    /// visible until the new one arrives.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        self.load_generation += 1;
        let generation = self.load_generation;
        self.load = LoadState::Loading;
        cx.emit(RepoEvent::LoadStateChanged);
        cx.notify();
        let repo = self.repo.clone();
        let opts = self.log_options.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move { repo.load_snapshot(&opts) })
                .await;
            this.update(cx, |this, cx| {
                if generation != this.load_generation {
                    return;
                }
                match result {
                    Ok(snapshot) => {
                        this.load = LoadState::Loaded;
                        let changed = this.snapshot.as_deref() != Some(&snapshot);
                        if changed {
                            this.snapshot = Some(Arc::new(snapshot));
                            cx.emit(RepoEvent::SnapshotChanged);
                        }
                    }
                    Err(err) => this.load = LoadState::Failed(err.to_string()),
                }
                cx.emit(RepoEvent::LoadStateChanged);
                cx.notify();
                if std::mem::take(&mut this.refresh_pending) {
                    this.refresh(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    pub fn load_more(&mut self, cx: &mut Context<Self>) {
        let more = Settings::get(cx).graph.load_more_commits;
        if self.snapshot.as_ref().is_some_and(|s| s.more_available)
            && self.load != LoadState::Loading
        {
            self.log_options.max_count += more;
            self.refresh(cx);
        }
    }

    pub fn is_fetching(&self) -> bool {
        matches!(self.fetch, FetchState::Fetching(_))
    }

    /// Fetch all remotes with progress, then refresh.
    pub fn fetch(&mut self, cx: &mut Context<Self>) {
        if self.is_fetching() {
            return;
        }
        self.fetch = FetchState::Fetching(None);
        cx.emit(RepoEvent::FetchStateChanged);
        cx.notify();
        let repo = self.repo.clone();
        let (prune, prune_tags) = {
            let f = &Settings::get(cx).fetch;
            (f.prune, f.prune_tags)
        };
        let (tx, rx) = smol_channel();
        let mute = self.mute_watcher();
        cx.spawn(async move |this, cx| {
            let _mute = mute;
            let task = cx.background_spawn(async move {
                repo.fetch(None, prune, prune_tags, &mut |p| {
                    let _ = tx.try_send(p);
                })
            });
            // Forward progress while the fetch runs.
            let progress = {
                let this = this.clone();
                let mut cx = cx.clone();
                async move {
                    while let Ok(p) = rx.recv().await {
                        let ok = this
                            .update(&mut cx, |this, cx| {
                                this.fetch = FetchState::Fetching(Some(p));
                                cx.emit(RepoEvent::FetchStateChanged);
                                cx.notify();
                            })
                            .is_ok();
                        if !ok {
                            break;
                        }
                    }
                }
            };
            let (result, _) = futures_join(task, progress).await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.fetch = FetchState::Idle;
                        this.last_fetched = Some(Instant::now());
                    }
                    Err(err) => this.fetch = FetchState::Failed(err.to_string()),
                }
                cx.emit(RepoEvent::FetchStateChanged);
                cx.notify();
                this.refresh(cx);
            })
            .ok();
        })
        .detach();
    }

    /// Run a git action; refreshes afterwards. The task resolves to the error
    /// message on failure (also stored in `self.action`).
    #[allow(dead_code)] // Public model API; the UI uses `run_action_detailed`.
    pub fn run_action(
        &mut self,
        action: GitAction,
        cx: &mut Context<Self>,
    ) -> Task<Result<(), String>> {
        let task = self.run_action_detailed(action, cx);
        cx.background_spawn(async move { task.await.map(|_| ()).map_err(|f| f.message) })
    }

    /// The current branch, if HEAD is on one (per the last snapshot).
    pub fn head_branch(&self) -> Option<&str> {
        self.snapshot.as_ref().and_then(|s| match &s.head {
            HeadState::Branch { name, .. } => Some(name.as_str()),
            _ => None,
        })
    }

    /// Like [`Self::run_action`], with git's output on success and a
    /// conflict flag on failure. The progress title names the current branch.
    pub fn run_action_detailed(
        &mut self,
        action: GitAction,
        cx: &mut Context<Self>,
    ) -> Task<Result<ym_git::ActionOutput, ActionFailure>> {
        let title = action.title_with_head(self.head_branch());
        self.action = ActionState::Running {
            title: title.clone(),
        };
        cx.emit(RepoEvent::ActionStateChanged);
        cx.notify();
        let repo = self.repo.clone();
        let mute = self.mute_watcher();
        cx.spawn(async move |this, cx| {
            let result = cx.background_spawn(async move { repo.run(&action) }).await;
            drop(mute);
            let result = result.map_err(|e| ActionFailure {
                conflict: e.is_conflict(),
                message: e.to_string(),
            });
            this.update(cx, |this, cx| {
                this.action = match &result {
                    Ok(_) => ActionState::Idle,
                    Err(f) => ActionState::Failed {
                        title,
                        message: f.message.clone(),
                    },
                };
                cx.emit(RepoEvent::ActionStateChanged);
                this.refresh(cx);
            })
            .ok();
            result
        })
    }

    /// Mark the repository busy for an operation that runs git outside
    /// [`Self::run_action_detailed`] (e.g. a pull across submodules): sets
    /// the running state and mutes the watcher until the returned guard is
    /// dropped. Call [`Self::end_external_action`] afterwards.
    pub fn begin_external_action(
        &mut self,
        title: String,
        cx: &mut Context<Self>,
    ) -> Option<ym_git::watcher::MuteGuard> {
        self.action = ActionState::Running { title };
        cx.emit(RepoEvent::ActionStateChanged);
        cx.notify();
        self.mute_watcher()
    }

    /// End of [`Self::begin_external_action`]: back to idle, then refresh.
    pub fn end_external_action(&mut self, cx: &mut Context<Self>) {
        self.action = ActionState::Idle;
        cx.emit(RepoEvent::ActionStateChanged);
        self.request_refresh(cx);
    }

    pub fn is_loading(&self) -> bool {
        self.load == LoadState::Loading
    }

    pub fn is_running_action(&self) -> bool {
        matches!(self.action, ActionState::Running { .. })
    }

    /// Refresh now, or right after the load in flight finishes.
    pub fn request_refresh(&mut self, cx: &mut Context<Self>) {
        if self.is_loading() {
            self.refresh_pending = true;
        } else {
            self.refresh(cx);
        }
    }

    fn mute_watcher(&self) -> Option<ym_git::watcher::MuteGuard> {
        self.watcher.as_ref().map(|w| w.mute(MUTE_GRACE))
    }

    /// Start a debounced file watcher (created on the background executor)
    /// that refreshes the snapshot on repository / work tree changes. Also
    /// seeds `last_fetched` from `FETCH_HEAD`'s modification time.
    pub fn start_watching(&mut self, cx: &mut Context<Self>) {
        if self.watcher.is_some() || self._watch_task.is_some() {
            return;
        }
        let root = self.root();
        let git_dir = self.repo.common_dir().to_path_buf();
        let (tx, rx) = async_channel::unbounded::<ChangeKind>();
        self._watch_task = Some(cx.spawn(async move |this, cx| {
            let setup = cx
                .background_spawn(async move {
                    let fetched_ago = std::fs::metadata(git_dir.join("FETCH_HEAD"))
                        .and_then(|m| m.modified())
                        .ok()
                        .and_then(|t| t.elapsed().ok());
                    let watcher = RepoWatcher::new(
                        &root,
                        WATCH_DEBOUNCE,
                        Box::new(move |kind| {
                            let _ = tx.try_send(kind);
                        }),
                    );
                    (watcher, fetched_ago)
                })
                .await;
            let (watcher, fetched_ago) = setup;
            let ok = this
                .update(cx, |this, _| {
                    if this.last_fetched.is_none() {
                        this.last_fetched =
                            fetched_ago.and_then(|ago| Instant::now().checked_sub(ago));
                    }
                    match watcher {
                        Ok(w) => this.watcher = Some(Arc::new(w)),
                        Err(err) => log::warn!("watching {} failed: {err}", this.name),
                    }
                    this.watcher.is_some()
                })
                .unwrap_or(false);
            if !ok {
                return;
            }
            while let Ok(_kind) = rx.recv().await {
                // Coalesce bursts.
                while rx.try_recv().is_ok() {}
                let alive = this
                    .update(cx, |this, cx| {
                        if !this.is_running_action() {
                            this.request_refresh(cx);
                        }
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        }));
    }

    pub fn details(&self, target: DiffTarget, cx: &App) -> Task<Result<CommitDetails, String>> {
        let repo = self.repo.clone();
        cx.background_spawn(async move { repo.details(&target).map_err(|e| e.to_string()) })
    }

    pub fn file_diff(
        &self,
        target: DiffTarget,
        path: String,
        cx: &App,
    ) -> Task<Result<FileDiff, String>> {
        let repo = self.repo.clone();
        let context = Settings::get(cx).graph.diff_context_lines;
        cx.background_spawn(async move {
            repo.file_diff(&target, &path, context)
                .map_err(|e| e.to_string())
        })
    }
}

// Small helpers so we don't depend on a specific async runtime crate.
fn smol_channel() -> (
    async_channel::Sender<FetchProgress>,
    async_channel::Receiver<FetchProgress>,
) {
    async_channel::unbounded()
}

async fn futures_join<A: std::future::Future, B: std::future::Future>(
    a: A,
    b: B,
) -> (A::Output, B::Output) {
    futures::join!(a, b)
}
