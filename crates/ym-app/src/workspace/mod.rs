//! Window shell (owned by the workspace work stream): title bar + toolbar,
//! sidebar (repos with submodule trees), repo switching, settings page,
//! command palette, status bar, auto-fetch scheduling, file watchers.
//!
//! The repository list in [`Settings::repositories`] is the source of truth:
//! every edit (add / remove / rename / reorder, from the sidebar or the
//! settings page) goes through `Settings::update`, and the workspace
//! reconciles its open repositories with it.

mod palette;
mod settings_page;
mod sidebar;
mod status_bar;
mod title_bar;
mod toolbar;
pub mod util;
mod welcome;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use gpui_kit::component::input::InputState;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme, TitleBar, WindowExt};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_core::SubmoduleInfo;

use crate::actions::*;
use crate::board_view::{BoardEvent, BoardView};
use crate::graph_view::{GraphView, GraphViewEvent};
use crate::repo_model::{FetchState, LoadState, RepoEvent, RepoModel};
use crate::settings::{MainView, RepoEntry, Settings};

use palette::Palette;
use settings_page::SettingsPage;
use toolbar::Toolbar;

pub struct RepoTab {
    pub model: Entity<RepoModel>,
    pub view: Entity<GraphView>,
    /// The branch board of the same repository (Graph / Board toggle).
    pub board: Entity<BoardView>,
    _subs: Vec<Subscription>,
}

/// A repository that is opening, open, or could not be opened.
pub enum TabState {
    Opening,
    Open(RepoTab),
    Error(String),
}

impl TabState {
    pub fn tab(&self) -> Option<&RepoTab> {
        match self {
            TabState::Open(t) => Some(t),
            _ => None,
        }
    }
}

/// A top-level repository in the sidebar (Cmd/Ctrl+N order).
pub struct RepoSlot {
    pub path: PathBuf,
    pub custom_name: Option<String>,
    pub state: TabState,
    /// Submodule tree collapsed.
    pub collapsed: bool,
}

impl RepoSlot {
    pub fn display_name(&self, cx: &App) -> SharedString {
        if let Some(name) = &self.custom_name {
            return name.clone().into();
        }
        if let Some(tab) = self.state.tab() {
            return tab.model.read(cx).name.clone();
        }
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.path.display().to_string())
            .into()
    }
}

/// Lazily loaded submodule list of a submodule (for nested trees).
pub struct SubTree {
    pub loading: bool,
    pub items: Vec<SubmoduleInfo>,
    pub error: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Graph,
    Settings,
}

/// Payload while dragging a repository row in the sidebar.
#[derive(Clone)]
pub struct DraggedRepo {
    pub index: usize,
    pub name: SharedString,
}

impl Render for DraggedRepo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_3()
            .py_1()
            .rounded(cx.theme().radius)
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().primary)
            .text_sm()
            .shadow_md()
            .child(self.name.clone())
    }
}

pub struct Workspace {
    pub slots: Vec<RepoSlot>,
    pub active: usize,
    /// Submodule (absolute path) of the active repo shown instead of it.
    pub active_sub: Option<PathBuf>,
    /// Opened submodules, keyed by absolute path.
    pub children: HashMap<PathBuf, TabState>,
    pub sub_trees: HashMap<PathBuf, SubTree>,
    pub expanded_subs: HashSet<PathBuf>,
    pub page: Page,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    resizing_sidebar: bool,
    pub rename: Option<(PathBuf, Entity<InputState>)>,
    toolbar: Entity<Toolbar>,
    settings_page: Option<Entity<SettingsPage>>,
    palette: Option<Entity<Palette>>,
    /// Models that already did their fetch-on-open.
    fetched_on_open: HashSet<EntityId>,
    /// Resolved default branch per repository / submodule path (as shown
    /// in the sidebar: model roots and submodule `abs_path`s).
    pub default_branches: HashMap<PathBuf, Option<ym_git::multi::DefaultBranch>>,
    /// Default-branch overrides the cache was computed with.
    default_overrides: std::collections::BTreeMap<PathBuf, String>,
    focus: FocusHandle,
    _subs: Vec<Subscription>,
    _scheduler: Task<()>,
    _clock: Task<()>,
}

const AUTO_FETCH_TICK: Duration = Duration::from_secs(20);

/// The window's workspace, for code outside it that needs the repository
/// list (multi-repository git actions).
struct WorkspaceGlobal(WeakEntity<Workspace>);
impl Global for WorkspaceGlobal {}

/// Top-level repositories of the list in order: (root, display name). Open
/// repositories report their resolved root.
pub fn repo_list(cx: &App) -> Vec<(PathBuf, String)> {
    let Some(ws) = cx
        .try_global::<WorkspaceGlobal>()
        .and_then(|g| g.0.upgrade())
    else {
        return Vec::new();
    };
    let ws = ws.read(cx);
    ws.slots
        .iter()
        .map(|s| {
            let path = s
                .state
                .tab()
                .map(|t| t.model.read(cx).root())
                .unwrap_or_else(|| s.path.clone());
            (path, s.display_name(cx).to_string())
        })
        .collect()
}

/// Every open repository model (top-level repositories and opened submodules).
pub fn open_models(cx: &App) -> Vec<Entity<RepoModel>> {
    cx.try_global::<WorkspaceGlobal>()
        .and_then(|g| g.0.upgrade())
        .map(|ws| ws.read(cx).all_models())
        .unwrap_or_default()
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let toolbar = cx.new(|cx| Toolbar::new(window, cx));
        window.defer(cx, crate::updates::init);
        cx.set_global(WorkspaceGlobal(cx.weak_entity()));
        let settings = Settings::get(cx).clone();
        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &toolbar,
            window,
            |this, _, e: &toolbar::ToolbarEvent, window, cx| match e {
                toolbar::ToolbarEvent::Done => this.focus_active(window, cx),
            },
        ));
        subs.push(
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                this.reconcile(window, cx);
                let overrides = Settings::get(cx).default_branch_overrides();
                if overrides != this.default_overrides {
                    this.default_overrides = overrides;
                    let paths: Vec<PathBuf> = this.default_branches.keys().cloned().collect();
                    for p in paths {
                        this.resolve_default_branch(p, cx);
                    }
                }
                let a = &Settings::get(cx).appearance;
                if !this.resizing_sidebar {
                    this.sidebar_visible = a.sidebar_visible;
                    this.sidebar_width = a.sidebar_width;
                }
                cx.notify();
            }),
        );
        subs.push(cx.observe_window_appearance(window, |_, _, cx| {
            if Settings::get(cx).appearance.theme == crate::settings::ThemeMode::System {
                crate::theme::apply(cx);
            }
        }));
        // Periodic auto-fetch.
        let scheduler = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AUTO_FETCH_TICK).await;
                if this
                    .update(cx, |this, cx| this.auto_fetch_tick(cx))
                    .is_err()
                {
                    break;
                }
            }
        });
        // Re-render once a minute so "fetched 3m ago" stays fresh.
        let clock = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(30))
                    .await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        });
        let mut this = Self {
            slots: Vec::new(),
            active: settings.active_repository,
            active_sub: None,
            children: HashMap::new(),
            sub_trees: HashMap::new(),
            expanded_subs: HashSet::new(),
            page: Page::Graph,
            sidebar_visible: settings.appearance.sidebar_visible,
            sidebar_width: settings.appearance.sidebar_width,
            resizing_sidebar: false,
            rename: None,
            toolbar,
            settings_page: None,
            palette: None,
            fetched_on_open: HashSet::new(),
            default_branches: HashMap::new(),
            default_overrides: settings.default_branch_overrides(),
            focus: cx.focus_handle(),
            _subs: subs,
            _scheduler: scheduler,
            _clock: clock,
        };
        this.reconcile(window, cx);
        if this.active >= this.slots.len() {
            this.active = 0;
        }
        this.sync_toolbar(window, cx);
        this
    }

    // ------------------------------------------------------------------
    // Repository list
    // ------------------------------------------------------------------

    /// Bring `slots` in line with `Settings::repositories`.
    fn reconcile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let entries = Settings::get(cx).repositories.clone();
        let unchanged = entries.len() == self.slots.len()
            && entries
                .iter()
                .zip(&self.slots)
                .all(|(e, s)| e.path == s.path && e.name == s.custom_name);
        if unchanged {
            return;
        }
        let active_path = self.slots.get(self.active).map(|s| s.path.clone());
        let mut old: Vec<RepoSlot> = std::mem::take(&mut self.slots);
        let mut to_open = Vec::new();
        for entry in entries {
            if self.slots.iter().any(|s| s.path == entry.path) {
                continue; // duplicate entry
            }
            let slot = match old.iter().position(|s| s.path == entry.path) {
                Some(ix) => {
                    let mut slot = old.remove(ix);
                    if slot.custom_name != entry.name {
                        slot.custom_name = entry.name.clone();
                        if let Some(tab) = slot.state.tab() {
                            let name = entry.name.clone();
                            let path = slot.path.clone();
                            tab.model.update(cx, |m, cx| {
                                m.name = name.unwrap_or_else(|| default_name(&path)).into();
                                cx.notify();
                            });
                        }
                    }
                    slot
                }
                None => {
                    to_open.push(entry.path.clone());
                    RepoSlot {
                        path: entry.path.clone(),
                        custom_name: entry.name.clone(),
                        state: TabState::Opening,
                        collapsed: false,
                    }
                }
            };
            self.slots.push(slot);
        }
        // Drop children of removed repos.
        for removed in &old {
            self.children.retain(|p, _| !p.starts_with(&removed.path));
            self.sub_trees.retain(|p, _| !p.starts_with(&removed.path));
        }
        let active_changed;
        if let Some(path) = active_path {
            match self.slots.iter().position(|s| s.path == path) {
                Some(ix) => {
                    active_changed = false;
                    self.active = ix;
                }
                None => {
                    active_changed = true;
                    self.active = self.active.min(self.slots.len().saturating_sub(1));
                    self.active_sub = None;
                }
            }
        } else {
            active_changed = true;
            self.active = self.active.min(self.slots.len().saturating_sub(1));
        }
        for path in to_open {
            self.open_slot(path, window, cx);
        }
        if active_changed {
            self.persist_active(cx);
            self.sync_toolbar(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn open_slot(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let open_path = path.clone();
        cx.spawn_in(window, async move |this, cx| {
            let result = cx
                .background_spawn(async move { ym_git::Repo::open(&open_path) })
                .await;
            this.update_in(cx, |this, window, cx| {
                let Some(ix) = this.slots.iter().position(|s| s.path == path) else {
                    return;
                };
                let name = this.slots[ix].custom_name.clone();
                this.slots[ix].state = match result {
                    Ok(repo) => TabState::Open(this.make_tab(repo, name, window, cx)),
                    Err(err) => TabState::Error(err.to_string()),
                };
                if ix == this.active && this.active_sub.is_none() {
                    this.sync_toolbar(window, cx);
                    this.focus_active(window, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn make_tab(
        &mut self,
        repo: ym_git::Repo,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> RepoTab {
        let model = cx.new(|cx| RepoModel::new(repo, name, cx));
        model.update(cx, |m, cx| {
            m.refresh(cx);
            m.start_watching(cx);
        });
        let view = cx.new(|cx| GraphView::new(model.clone(), window, cx));
        let board = cx.new(|cx| BoardView::new(model.clone(), window, cx));
        let subs = vec![
            cx.observe(&model, |_, _, cx| cx.notify()),
            cx.subscribe_in(&model, window, Self::on_repo_event),
            cx.subscribe_in(&view, window, Self::on_graph_event),
            cx.subscribe_in(&board, window, Self::on_board_event),
        ];
        RepoTab {
            model,
            view,
            board,
            _subs: subs,
        }
    }

    fn on_repo_event(
        &mut self,
        model: &Entity<RepoModel>,
        event: &RepoEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            RepoEvent::LoadStateChanged => {
                let m = model.read(cx);
                if m.load == LoadState::Loaded && !self.fetched_on_open.contains(&model.entity_id())
                {
                    self.fetched_on_open.insert(model.entity_id());
                    let has_remotes = m.snapshot.as_ref().is_some_and(|s| !s.remotes.is_empty());
                    if Settings::get(cx).fetch.fetch_on_open && has_remotes {
                        model.update(cx, |m, cx| m.fetch(cx));
                    }
                }
            }
            RepoEvent::SnapshotChanged => {
                // Default branches (sidebar tooltips) of the repo and its submodules.
                let mut paths = vec![model.read(cx).root()];
                if let Some(s) = &model.read(cx).snapshot {
                    paths.extend(
                        s.submodules
                            .iter()
                            .filter(|s| s.initialized)
                            .map(|s| s.abs_path.clone()),
                    );
                }
                for p in paths {
                    self.resolve_default_branch(p, cx);
                }
                // Nested submodule lists under this repo may be stale.
                let root = model.read(cx).root();
                let stale: Vec<PathBuf> = self
                    .sub_trees
                    .keys()
                    .filter(|p| p.starts_with(&root) && **p != root)
                    .cloned()
                    .collect();
                for path in stale {
                    if self.expanded_subs.contains(&path) {
                        self.load_sub_tree(path, cx);
                    } else {
                        self.sub_trees.remove(&path);
                    }
                }
            }
            RepoEvent::FetchStateChanged => {
                let m = model.read(cx);
                if let FetchState::Failed(msg) = &m.fetch {
                    let title = format!("Fetch failed — {}", m.name);
                    window.push_notification(
                        Notification::error(first_lines(msg, 6)).title(title),
                        cx,
                    );
                }
            }
            // Action failures are reported by `git_actions` (error / conflict dialogs).
            RepoEvent::ActionStateChanged => {}
        }
        if self.active_model().is_some_and(|m| &m == model) {
            self.toolbar.update(cx, |t, cx| t.model_changed(window, cx));
        }
        cx.notify();
    }

    fn on_board_event(
        &mut self,
        board: &Entity<BoardView>,
        event: &BoardEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            BoardEvent::ShowInGraph(name) => {
                let Some(tab) = self.active_tab() else { return };
                if tab.board.entity_id() != board.entity_id() {
                    return;
                }
                let view = tab.view.clone();
                Settings::update(cx, |s| s.appearance.main_view = MainView::Graph);
                view.update(cx, |v, cx| v.reveal_ref(name, cx));
                self.focus_active(window, cx);
                cx.notify();
            }
        }
    }

    /// Switch between the commit graph and the branch board.
    fn toggle_board(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Graph;
        Settings::update(cx, |s| {
            s.appearance.main_view = match s.appearance.main_view {
                MainView::Graph => MainView::Board,
                MainView::Board => MainView::Graph,
            }
        });
        self.focus_active(window, cx);
        cx.notify();
    }

    fn on_graph_event(
        &mut self,
        view: &Entity<GraphView>,
        event: &GraphViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            GraphViewEvent::OpenRepository(path) => {
                // The parent is the top-level repo containing the emitting view.
                let root = view.read(cx).model.read(cx).root();
                let parent = self
                    .slots
                    .iter()
                    .position(|s| root.starts_with(&s.path) || s.path == root)
                    .unwrap_or(self.active);
                self.open_submodule(parent, path.clone(), window, cx);
            }
        }
    }

    pub fn active_tab(&self) -> Option<&RepoTab> {
        match &self.active_sub {
            Some(p) => self.children.get(p).and_then(|t| t.tab()),
            None => self.slots.get(self.active).and_then(|s| s.state.tab()),
        }
    }

    pub fn active_state(&self) -> Option<&TabState> {
        match &self.active_sub {
            Some(p) => self.children.get(p),
            None => self.slots.get(self.active).map(|s| &s.state),
        }
    }

    /// The active repository for git actions (with its graph view).
    pub fn git_ctx(&self, _cx: &App) -> Option<crate::git_actions::GitCtx> {
        let tab = self.active_tab()?;
        Some(crate::git_actions::GitCtx::new(
            tab.model.clone(),
            Some(tab.view.downgrade()),
        ))
    }

    pub fn active_model(&self) -> Option<Entity<RepoModel>> {
        self.active_tab().map(|t| t.model.clone())
    }

    /// All open repo models (top-level + opened submodules).
    pub fn all_models(&self) -> Vec<Entity<RepoModel>> {
        self.slots
            .iter()
            .filter_map(|s| s.state.tab())
            .chain(self.children.values().filter_map(|t| t.tab()))
            .map(|t| t.model.clone())
            .collect()
    }

    fn sync_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let model = self.active_model();
        self.toolbar
            .update(cx, |t, cx| t.set_model(model, window, cx));
    }

    fn focus_active(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.page != Page::Graph || self.palette.is_some() {
            return;
        }
        match self.active_tab() {
            Some(tab) if Settings::get(cx).appearance.main_view == MainView::Board => {
                tab.board.focus_handle(cx).focus(window, cx)
            }
            Some(tab) => tab.view.focus_handle(cx).focus(window, cx),
            None => self.focus.focus(window, cx),
        }
    }

    fn persist_active(&self, cx: &mut Context<Self>) {
        let active = self.active;
        if Settings::get(cx).active_repository != active {
            Settings::update(cx, |s| s.active_repository = active);
        }
    }

    pub fn switch_to(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if index >= self.slots.len() {
            return;
        }
        self.active = index;
        self.active_sub = None;
        self.page = Page::Graph;
        self.persist_active(cx);
        self.sync_toolbar(window, cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn open_submodule(
        &mut self,
        parent: usize,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if parent < self.slots.len() {
            self.active = parent;
            self.persist_active(cx);
        }
        self.page = Page::Graph;
        self.active_sub = Some(path.clone());
        // Make sure the node is visible in the sidebar.
        if let Some(slot) = self.slots.get_mut(parent) {
            slot.collapsed = false;
        }
        let mut ancestor = path.parent();
        while let Some(a) = ancestor {
            if self.slots.get(parent).is_some_and(|s| a == s.path) || a.as_os_str().is_empty() {
                break;
            }
            self.expanded_subs.insert(a.to_path_buf());
            ancestor = a.parent();
        }
        if !matches!(self.children.get(&path), Some(TabState::Open(_))) {
            self.children.insert(path.clone(), TabState::Opening);
            let open_path = path.clone();
            cx.spawn_in(window, async move |this, cx| {
                let result = cx
                    .background_spawn(async move { ym_git::Repo::open(&open_path) })
                    .await;
                this.update_in(cx, |this, window, cx| {
                    if !this.children.contains_key(&path) {
                        return;
                    }
                    let state = match result {
                        Ok(repo) => TabState::Open(this.make_tab(repo, None, window, cx)),
                        Err(err) => TabState::Error(err.to_string()),
                    };
                    this.children.insert(path.clone(), state);
                    if this.active_sub.as_ref() == Some(&path) {
                        this.sync_toolbar(window, cx);
                        this.focus_active(window, cx);
                    }
                    cx.notify();
                })
                .ok();
            })
            .detach();
        }
        self.sync_toolbar(window, cx);
        self.focus_active(window, cx);
        cx.notify();
    }

    pub fn toggle_sub_expanded(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.expanded_subs.remove(&path) {
            self.expanded_subs.insert(path.clone());
            if !self.sub_trees.contains_key(&path) {
                self.load_sub_tree(path, cx);
            }
        }
        cx.notify();
    }

    /// Resolve the default branch of the repository at `path` in the
    /// background (for the sidebar tooltip).
    pub fn resolve_default_branch(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.default_branches.entry(path.clone()).or_insert(None);
        let o = crate::git_actions::multi::default_override(&path, cx);
        let p = path.clone();
        cx.spawn(async move |this, cx| {
            let d = cx
                .background_spawn(async move {
                    ym_git::Repo::open(&p)
                        .ok()
                        .and_then(|r| r.default_branch(o.as_deref()))
                })
                .await;
            this.update(cx, |this, cx| {
                this.default_branches.insert(path, d);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// "Default branch: dev (origin/HEAD)" for tooltips, if known.
    pub fn default_branch_line(&self, path: &Path) -> Option<String> {
        use ym_git::multi::DefaultSource as S;
        let d = self.default_branches.get(path)?.as_ref()?;
        let src = match d.source {
            S::Override => "set by you",
            S::Gitmodules => ".gitmodules",
            S::RemoteHead => "remote HEAD",
            S::Guess => "guessed",
        };
        Some(format!("Default branch: {} ({src})", d.name))
    }

    fn load_sub_tree(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let entry = self.sub_trees.entry(path.clone()).or_insert(SubTree {
            loading: true,
            items: Vec::new(),
            error: None,
        });
        entry.loading = true;
        let load_path = path.clone();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_spawn(async move {
                    ym_git::Repo::open(&load_path).and_then(|r| r.submodules())
                })
                .await;
            this.update(cx, |this, cx| {
                let tree = this.sub_trees.entry(path).or_insert(SubTree {
                    loading: false,
                    items: Vec::new(),
                    error: None,
                });
                tree.loading = false;
                match result {
                    Ok(items) => {
                        let subs: Vec<PathBuf> = items
                            .iter()
                            .filter(|s| s.initialized)
                            .map(|s| s.abs_path.clone())
                            .collect();
                        tree.items = items;
                        tree.error = None;
                        for p in subs {
                            this.resolve_default_branch(p, cx);
                        }
                    }
                    Err(err) => tree.error = Some(err.to_string()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub fn add_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        let existing: Vec<PathBuf> = Settings::get(cx)
            .repositories
            .iter()
            .map(|e| e.path.clone())
            .collect();
        let new: Vec<PathBuf> = paths
            .into_iter()
            .filter(|p| p.is_dir())
            .filter(|p| !existing.contains(p))
            .collect();
        if new.is_empty() {
            return;
        }
        let first_new = existing.len();
        Settings::update(cx, |s| {
            for path in new {
                s.repositories.push(RepoEntry { path, name: None });
            }
            s.active_repository = first_new;
        });
    }

    fn prompt_add_repository(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: true,
            prompt: Some("Add Repository".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                this.update(cx, |this, cx| this.add_paths(paths, cx)).ok();
            }
        })
        .detach();
    }

    pub fn remove_repository(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(path) = self.slots.get(index).map(|s| s.path.clone()) else {
            return;
        };
        Settings::update(cx, |s| {
            s.repositories.retain(|e| e.path != path);
            s.active_repository = s
                .active_repository
                .min(s.repositories.len().saturating_sub(1));
        });
    }

    pub fn move_repository(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let len = self.slots.len();
        if from >= len || to >= len || from == to {
            return;
        }
        Settings::update(cx, |s| {
            if from < s.repositories.len() && to < s.repositories.len() {
                let e = s.repositories.remove(from);
                s.repositories.insert(to, e);
            }
        });
    }

    pub fn start_rename(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.slots.get(index) else {
            return;
        };
        let name = slot.display_name(cx);
        let path = slot.path.clone();
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(name)
                .placeholder("Repository name")
        });
        input.update(cx, |i, cx| i.focus(window, cx));
        let sub = cx.subscribe_in(
            &input,
            window,
            |this, input, event: &gpui_kit::component::input::InputEvent, window, cx| {
                use gpui_kit::component::input::InputEvent;
                match event {
                    InputEvent::PressEnter { .. } => {
                        let value = input.read(cx).value().trim().to_string();
                        this.finish_rename(Some(value), window, cx);
                    }
                    InputEvent::Blur => this.finish_rename(None, window, cx),
                    _ => {}
                }
            },
        );
        self._subs.push(sub);
        self.rename = Some((path, input));
        cx.notify();
    }

    fn finish_rename(
        &mut self,
        value: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((path, _)) = self.rename.take() else {
            return;
        };
        if let Some(value) = value {
            let default = default_name(&path);
            let name = (!value.is_empty() && value != default).then_some(value);
            Settings::update(cx, |s| {
                if let Some(e) = s.repositories.iter_mut().find(|e| e.path == path) {
                    e.name = name;
                }
            });
        }
        self.focus_active(window, cx);
        cx.notify();
    }

    // ------------------------------------------------------------------
    // Fetching
    // ------------------------------------------------------------------

    fn auto_fetch_tick(&mut self, cx: &mut Context<Self>) {
        let f = Settings::get(cx).fetch.clone();
        if !f.auto_fetch || f.interval_minutes == 0 {
            return;
        }
        let interval = Duration::from_secs(u64::from(f.interval_minutes) * 60);
        for model in self.all_models() {
            let due = {
                let m = model.read(cx);
                let has_remotes = m.snapshot.as_ref().is_some_and(|s| !s.remotes.is_empty());
                has_remotes
                    && !m.is_fetching()
                    && !m.is_running_action()
                    && m.last_fetched.is_none_or(|t| t.elapsed() >= interval)
                    && !matches!(m.fetch, FetchState::Failed(_) if m.last_fetched.is_none_or(|t: Instant| t.elapsed() < interval))
            };
            if due {
                model.update(cx, |m, cx| m.fetch(cx));
            }
        }
    }

    fn fetch_active(&mut self, cx: &mut Context<Self>) {
        if let Some(model) = self.active_model() {
            model.update(cx, |m, cx| m.fetch(cx));
        }
    }

    fn fetch_all(&mut self, cx: &mut Context<Self>) {
        for model in self.all_models() {
            model.update(cx, |m, cx| m.fetch(cx));
        }
    }

    // ------------------------------------------------------------------
    // Pages / overlays
    // ------------------------------------------------------------------

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_palette(window, cx);
        if self.settings_page.is_none() {
            let page = cx.new(|cx| SettingsPage::new(window, cx));
            self._subs.push(cx.subscribe_in(
                &page,
                window,
                |this, _, _: &settings_page::CloseSettings, window, cx| {
                    this.close_settings(window, cx)
                },
            ));
            self.settings_page = Some(page);
        }
        self.page = Page::Settings;
        if let Some(page) = &self.settings_page {
            page.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Graph;
        self.settings_page = None;
        self.focus_active(window, cx);
        cx.notify();
    }

    fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.is_some() {
            self.close_palette(window, cx);
            return;
        }
        let repos: Vec<(usize, SharedString, SharedString)> = self
            .slots
            .iter()
            .enumerate()
            .map(|(i, s)| (i, s.display_name(cx), s.path.display().to_string().into()))
            .collect();
        let palette = cx.new(|cx| Palette::new(repos, window, cx));
        self._subs
            .push(cx.subscribe_in(&palette, window, Self::on_palette_event));
        palette.update(cx, |p, cx| p.focus(window, cx));
        self.palette = Some(palette);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.take().is_some() {
            self.focus_active(window, cx);
            cx.notify();
        }
    }

    fn on_palette_event(
        &mut self,
        _: &Entity<Palette>,
        event: &palette::PaletteEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette = None;
        match event {
            palette::PaletteEvent::Dismiss => self.focus_active(window, cx),
            palette::PaletteEvent::SwitchRepo(ix) => self.switch_to(*ix, window, cx),
            palette::PaletteEvent::Run(action) => {
                // Focus the graph first so graph-context actions reach it.
                self.page = Page::Graph;
                self.focus_active(window, cx);
                let action = action.boxed_clone();
                window.defer(cx, move |window, cx| {
                    window.dispatch_action(action, cx);
                });
            }
        }
        cx.notify();
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_visible = !self.sidebar_visible;
        let v = self.sidebar_visible;
        Settings::update(cx, |s| s.appearance.sidebar_visible = v);
        cx.notify();
    }

    fn step_repo(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let len = self.slots.len() as isize;
        if len == 0 {
            return;
        }
        let next = (self.active as isize + delta).rem_euclid(len) as usize;
        self.switch_to(next, window, cx);
    }

    fn render_main(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if self.page == Page::Settings
            && let Some(page) = &self.settings_page
        {
            return page.clone().into_any_element();
        }
        if self.slots.is_empty() {
            return welcome::render(cx).into_any_element();
        }
        let content: AnyElement = match self.active_state() {
            Some(TabState::Open(tab)) => div()
                .flex_1()
                .min_h_0()
                .size_full()
                .map(|d| match Settings::get(cx).appearance.main_view {
                    MainView::Graph => d.child(tab.view.clone()),
                    MainView::Board => d.child(tab.board.clone()),
                })
                .into_any_element(),
            Some(TabState::Error(err)) => welcome::render_error(err.clone(), cx).into_any_element(),
            _ => welcome::render_opening(cx).into_any_element(),
        };
        v_flex_full()
            .child(self.toolbar.clone())
            .child(div().flex_1().min_h_0().flex().flex_col().child(content))
            .into_any_element()
    }
}

fn v_flex_full() -> Div {
    div().flex().flex_col().size_full().min_w_0().min_h_0()
}

pub fn default_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn first_lines(s: &str, n: usize) -> String {
    let lines: Vec<&str> = s.trim().lines().take(n).collect();
    lines.join("\n")
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Keep focus inside the app after start-up / repo switches.
        if window.focused(cx).is_none() {
            self.focus_active(window, cx);
        }
        let theme = cx.theme().clone();
        let main = self.render_main(cx);
        let title_bar = title_bar::render(self, window, cx);
        let status_bar = status_bar::render(self, window, cx);
        let sidebar = (self.sidebar_visible && self.page == Page::Graph)
            .then(|| sidebar::render(self, window, cx));
        let palette = self.palette.clone();

        div()
            .id("workspace")
            .key_context("Workspace")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, a: &SwitchToRepo, w, cx| this.switch_to(a.index, w, cx)))
            .on_action(cx.listener(|this, _: &NextRepository, w, cx| this.step_repo(1, w, cx)))
            .on_action(cx.listener(|this, _: &PreviousRepository, w, cx| this.step_repo(-1, w, cx)))
            .on_action(cx.listener(|this, _: &OpenSettings, w, cx| this.open_settings(w, cx)))
            .on_action(cx.listener(|_, _: &CheckForUpdates, w, cx| {
                // Deferred: the notification layer is part of this window's root.
                w.defer(cx, crate::updates::check_now)
            }))
            .on_action(
                cx.listener(|this, _: &OpenCommandPalette, w, cx| this.toggle_palette(w, cx)),
            )
            .on_action(cx.listener(|this, _: &AddRepository, _, cx| this.prompt_add_repository(cx)))
            .on_action(cx.listener(|this, _: &CloseRepository, w, cx| {
                if this.active_sub.take().is_some() {
                    this.sync_toolbar(w, cx);
                    this.focus_active(w, cx);
                    cx.notify();
                } else {
                    this.remove_repository(this.active, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleBoardView, w, cx| this.toggle_board(w, cx)))
            .on_action(cx.listener(|this, _: &Refresh, w, cx| {
                if Settings::get(cx).appearance.main_view == MainView::Board
                    && let Some(tab) = this.active_tab()
                {
                    tab.board.update(cx, |b, cx| b.load_prs(cx));
                }
                if this.active_sub.is_none() {
                    this.refresh_slot(this.active, w, cx);
                } else if let Some(m) = this.active_model() {
                    m.update(cx, |m, cx| m.refresh(cx));
                }
            }))
            .on_action(cx.listener(|this, _: &Fetch, _, cx| this.fetch_active(cx)))
            .on_action(cx.listener(|this, _: &FetchAll, _, cx| this.fetch_all(cx)))
            .on_action(cx.listener(|this, _: &Pull, w, cx| {
                if let Some(ctx) = this.git_ctx(cx) {
                    crate::git_actions::pull_current(&ctx, w, cx);
                }
            }))
            .on_action(cx.listener(|_, _: &PullAll, w, cx| {
                crate::git_actions::multi::pull_all(w, cx);
            }))
            .on_action(cx.listener(|this, _: &PullWithSubmodules, w, cx| {
                if let Some(ctx) = this.git_ctx(cx) {
                    crate::git_actions::multi::pull_with_submodules(&ctx, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CheckoutDefaultBranches, w, cx| {
                if let Some(ctx) = this.git_ctx(cx) {
                    crate::git_actions::multi::checkout_defaults(&ctx, false, w, cx);
                }
            }))
            .on_action(
                cx.listener(|this, _: &CheckoutDefaultBranchesEverywhere, w, cx| {
                    if let Some(ctx) = this.git_ctx(cx) {
                        crate::git_actions::multi::checkout_defaults(&ctx, true, w, cx);
                    }
                }),
            )
            .on_action(cx.listener(|this, _: &Push, w, cx| {
                if let Some(ctx) = this.git_ctx(cx) {
                    crate::git_actions::push_current(&ctx, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &StashChanges, w, cx| {
                if let Some(ctx) = this.git_ctx(cx) {
                    crate::git_actions::stash_push(&ctx, w, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &LoadMoreCommits, _, cx| {
                if let Some(m) = this.active_model() {
                    m.update(cx, |m, cx| m.load_more(cx));
                }
            }))
            .on_action(cx.listener(|_, _: &ToggleRemoteBranches, _, cx| {
                Settings::update(cx, |s| {
                    s.graph.show_remote_branches = !s.graph.show_remote_branches
                });
            }))
            .on_action(cx.listener(|this, _: &ToggleBranchPatterns, _, cx| {
                this.toolbar.update(cx, |t, cx| t.toggle_patterns(cx));
            }))
            .on_action(cx.listener(|this, _: &ToggleBranchPatternMode, _, cx| {
                this.toolbar.update(cx, |t, cx| t.toggle_pattern_mode(cx));
            }))
            .on_action(cx.listener(|this, _: &FocusBranchPatterns, w, cx| {
                this.page = Page::Graph;
                this.toolbar.update(cx, |t, cx| t.focus_patterns(w, cx));
            }))
            .on_action(cx.listener(|this, _: &FocusBranchFilter, w, cx| {
                this.page = Page::Graph;
                this.toolbar
                    .update(cx, |t, cx| t.focus_branch_filter(w, cx));
            }))
            // Graph actions fired while focus is elsewhere (toolbar, sidebar):
            // focus the graph and re-dispatch once.
            .on_action(
                cx.listener(|this, _: &Find, w, cx| {
                    this.redispatch_to_graph(Box::new(Find), w, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &FindNext, w, cx| {
                this.redispatch_to_graph(Box::new(FindNext), w, cx)
            }))
            .on_action(cx.listener(|this, _: &FindPrevious, w, cx| {
                this.redispatch_to_graph(Box::new(FindPrevious), w, cx)
            }))
            .on_action(cx.listener(|this, _: &ScrollToHead, w, cx| {
                this.redispatch_to_graph(Box::new(ScrollToHead), w, cx)
            }))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                if this.resizing_sidebar {
                    this.sidebar_width = f32::from(e.position.x).clamp(180., 520.);
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.resizing_sidebar {
                        this.resizing_sidebar = false;
                        let w = this.sidebar_width;
                        Settings::update(cx, |s| s.appearance.sidebar_width = w);
                    }
                }),
            )
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.add_paths(paths.paths().to_vec(), cx);
            }))
            .drag_over::<ExternalPaths>(|style, _, _, cx| style.bg(cx.theme().drop_target))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme.background)
            .text_color(theme.foreground)
            .text_size(theme.font_size)
            .child(
                TitleBar::new()
                    // No traffic lights in full screen: no room kept for them.
                    .when(cfg!(target_os = "macos") && window.is_fullscreen(), |t| {
                        t.pl(px(12.))
                    })
                    .child(title_bar),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .children(sidebar)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .child(main),
                    ),
            )
            .child(status_bar)
            .children(palette.map(|p| palette::overlay(p, cx)))
    }
}

impl Workspace {
    fn redispatch_to_graph(
        &mut self,
        action: Box<dyn Action>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.active_tab().map(|t| t.view.clone()) else {
            return;
        };
        let handle = view.focus_handle(cx);
        if handle.contains_focused(window, cx) {
            return; // The graph view had its chance and didn't handle it.
        }
        self.page = Page::Graph;
        handle.focus(window, cx);
        window.defer(cx, move |window, cx| window.dispatch_action(action, cx));
    }

    pub(crate) fn start_sidebar_resize(&mut self, cx: &mut Context<Self>) {
        self.resizing_sidebar = true;
        cx.notify();
    }
}
