//! Persisted application settings (owned by the workspace/shell work stream,
//! except `graph`, which the graph view owns).
//!
//! Stored as JSON in the platform config dir (`<config>/yardmaster/settings.json`).
//! Every field has a default; unknown/missing fields fall back to defaults so
//! old files keep loading.

pub mod graph;
pub mod keymap;

use gpui_kit::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// All settings. Split in two:
///
/// * **Global** preferences: `appearance`, `fetch`, `updates`, `graph` (display),
///   `board` (display) and `keybindings`.
/// * **Repositories**: the list (`repositories`, `active_repository`) and
///   each repository's / submodule's own settings in `repos` (default branch,
///   branch order, branch filter), keyed by absolute path. A repository
///   without an entry uses the defaults.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
#[derive(Default)]
pub struct Settings {
    pub appearance: AppearanceSettings,
    pub fetch: FetchSettings,
    pub graph: graph::GraphSettings,
    pub board: BoardSettings,
    pub updates: UpdateSettings,
    /// User keybinding overrides: command id -> keystroke(s).
    pub keybindings: Vec<keymap::KeybindingOverride>,
    /// Repositories in switcher order (Cmd/Ctrl+1 = first).
    pub repositories: Vec<RepoEntry>,
    pub active_repository: usize,
    /// Settings of individual repositories and submodules, by absolute path.
    pub repos: std::collections::BTreeMap<PathBuf, RepoSettings>,
}

/// Long-lived branches of a repository in promotion order, production
/// first: the pinned lanes of the graph and the top row of the board, and
/// what "Merge into …" follows (dev → staging → nightly → master → main).
/// Names a repository doesn't have are simply skipped.
pub const DEFAULT_BRANCH_ORDER: &[&str] = &[
    "main",
    "master",
    "production",
    "nightly",
    "staging",
    "develop",
    "dev",
];

pub fn default_branch_order() -> Vec<String> {
    DEFAULT_BRANCH_ORDER.iter().map(|s| s.to_string()).collect()
}

/// The settings of one repository or submodule.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RepoSettings {
    /// Its default branch (compared with on the board, checked out by
    /// "check out default branches"). `None`: detected from `.gitmodules`
    /// `branch`, the remote's HEAD, or main / master / dev / develop.
    pub default_branch: Option<String>,
    /// Long-lived branches in promotion order (see [`DEFAULT_BRANCH_ORDER`]);
    /// `None`: that default list; empty: none.
    pub branch_order: Option<Vec<String>>,
    /// The toolbar's branch filter.
    pub branch_filter: BranchPatternSetting,
}

/// The toolbar's branch filter of one repository.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BranchPatternSetting {
    /// Comma-separated globs, e.g. `alice/*, !alice/old-*`.
    pub rules: String,
    pub enabled: bool,
    /// Hide matching branches instead of showing only them.
    pub exclude: bool,
}

impl RepoSettings {
    pub fn is_default(&self) -> bool {
        *self == RepoSettings::default()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct RepoEntry {
    pub path: PathBuf,
    /// Custom display name (defaults to folder name).
    pub name: Option<String>,
}

impl Default for RepoEntry {
    fn default() -> Self {
        Self {
            path: PathBuf::new(),
            name: None,
        }
    }
}

/// What the main area shows for a repository.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum MainView {
    /// Branch board: one card per branch, by state.
    #[default]
    Board,
    /// The commit graph.
    Graph,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BoardSettings {
    /// A branch whose newest commit is older than this is stale.
    pub stale_days: u32,
    /// Show the "Merged" column (branches with nothing beyond the base).
    pub show_merged: bool,
    /// Load pull requests, checks and reviews with the GitHub CLI.
    pub pull_requests: bool,
    /// Only branches of the current user.
    pub only_mine: bool,
}

impl Default for BoardSettings {
    fn default() -> Self {
        Self {
            stale_days: 14,
            show_merged: true,
            pull_requests: true,
            only_mine: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct UpdateSettings {
    /// Look for a new version once a day.
    pub check_automatically: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            check_automatically: true,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ThemeMode {
    System,
    Dark,
    Light,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AppearanceSettings {
    pub theme: ThemeMode,
    pub ui_font_size: f32,
    pub sidebar_visible: bool,
    pub sidebar_width: f32,
    /// Graph or branch board.
    pub main_view: MainView,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            ui_font_size: 13.0,
            sidebar_visible: true,
            sidebar_width: 260.0,
            main_view: MainView::Board,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct FetchSettings {
    pub auto_fetch: bool,
    pub interval_minutes: u32,
    pub prune: bool,
    pub prune_tags: bool,
    pub fetch_on_open: bool,
}

impl Default for FetchSettings {
    fn default() -> Self {
        Self {
            auto_fetch: true,
            interval_minutes: 5,
            prune: true,
            prune_tags: false,
            fetch_on_open: true,
        }
    }
}

impl Global for Settings {}

impl Settings {
    pub fn path() -> PathBuf {
        Self::dir("yardmaster")
    }

    fn dir(app: &str) -> PathBuf {
        dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(app)
            .join("settings.json")
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) -> anyhow::Result<()> {
        let path = Self::path();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_string_pretty(self)?)?;
        Ok(())
    }

    /// The settings of the repository / submodule at `root` (defaults when
    /// it has none). Paths match through symlinks.
    pub fn repo(&self, root: &std::path::Path) -> RepoSettings {
        if let Some(r) = self.repos.get(root) {
            return r.clone();
        }
        if self.repos.is_empty() {
            return RepoSettings::default();
        }
        let want = canonical(root);
        self.repos
            .iter()
            .find(|(p, _)| canonical(p) == want)
            .map(|(_, r)| r.clone())
            .unwrap_or_default()
    }

    /// Change the settings of the repository / submodule at `root` (an entry
    /// back at the defaults is removed).
    pub fn update_repo(&mut self, root: &std::path::Path, f: impl FnOnce(&mut RepoSettings)) {
        let mut r = self.repo(root);
        f(&mut r);
        let want = canonical(root);
        self.repos.retain(|p, _| p != root && canonical(p) != want);
        if !r.is_default() {
            self.repos.insert(root.to_path_buf(), r);
        }
    }

    /// The repository's own branch order, if it has one.
    pub fn repo_pinned_branches(&self, root: &std::path::Path) -> Option<Vec<String>> {
        self.repo(root).branch_order
    }

    /// The branch order in effect for the repository at `root`.
    pub fn pinned_branches_for(&self, root: &std::path::Path) -> Vec<String> {
        self.repo(root)
            .branch_order
            .unwrap_or_else(default_branch_order)
    }

    /// Set (`Some`) or reset (`None`: the default order) the branch order of
    /// the repository at `root`.
    pub fn set_repo_pinned_branches(&mut self, root: &std::path::Path, list: Option<Vec<String>>) {
        self.update_repo(root, |r| r.branch_order = list);
    }

    /// The branch filter of the repository at `root`.
    pub fn branch_pattern(&self, root: &std::path::Path) -> BranchPatternSetting {
        self.repo(root).branch_filter
    }

    /// Change the branch filter of the repository at `root`.
    pub fn update_branch_pattern(
        &mut self,
        root: &std::path::Path,
        f: impl FnOnce(&mut BranchPatternSetting),
    ) {
        self.update_repo(root, |r| f(&mut r.branch_filter));
    }

    /// Default-branch overrides of all repositories, by canonical path.
    pub fn default_branch_overrides(&self) -> std::collections::BTreeMap<PathBuf, String> {
        self.repos
            .iter()
            .filter_map(|(p, r)| {
                let b = r.default_branch.as_deref()?.trim();
                (!b.is_empty()).then(|| (canonical(p), b.to_string()))
            })
            .collect()
    }

    /// Set (`Some`) or clear (`None`: detect) the default branch of `root`.
    pub fn set_default_branch(&mut self, root: &std::path::Path, name: Option<String>) {
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        self.update_repo(root, |r| r.default_branch = name);
    }

    /// The pattern filter in effect for the repository at `root`: its rules
    /// plus its pinned branches, `None` when the filter is off.
    pub fn ref_patterns_for(&self, root: &std::path::Path) -> Option<ym_core::RefPatterns> {
        let p = self.branch_pattern(root);
        p.enabled.then(|| ym_core::RefPatterns {
            rules: ym_core::RefPatterns::parse_rules(&p.rules),
            always: self.pinned_branches_for(root),
            exclude: p.exclude,
        })
    }

    pub fn get(cx: &App) -> &Settings {
        cx.global::<Settings>()
    }

    /// Mutate, persist and notify observers (`cx.observe_global::<Settings>`).
    pub fn update(cx: &mut App, f: impl FnOnce(&mut Settings)) {
        cx.update_global::<Settings, _>(|s, _| {
            f(s);
            if let Err(err) = s.save() {
                log::error!("saving settings failed: {err:#}");
            }
        });
    }
}

fn canonical(p: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

pub fn init(cx: &mut App) {
    let settings = Settings::load();
    cx.set_global(settings);
    keymap::init(cx);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[::core::prelude::v1::test]
    fn repo_settings_are_per_path_and_defaults_are_not_stored() {
        let mut s = Settings::default();
        let a = Path::new("/nonexistent/a");
        assert_eq!(s.pinned_branches_for(a), default_branch_order());
        assert!(s.repos.is_empty());

        s.set_repo_pinned_branches(a, Some(vec!["main".into(), "dev".into()]));
        s.set_default_branch(a, Some(" dev ".into()));
        s.update_branch_pattern(a, |p| p.rules = "alice/*".into());
        assert_eq!(s.pinned_branches_for(a), ["main", "dev"]);
        assert_eq!(s.repo(a).default_branch.as_deref(), Some("dev"));
        assert_eq!(
            s.default_branch_overrides().get(a).map(String::as_str),
            Some("dev")
        );
        // Another repository is untouched.
        assert_eq!(s.repo(Path::new("/nonexistent/b")), RepoSettings::default());

        // Back to defaults: the entry disappears.
        s.set_repo_pinned_branches(a, None);
        s.set_default_branch(a, Some("  ".into()));
        s.update_branch_pattern(a, |p| *p = BranchPatternSetting::default());
        assert!(s.repos.is_empty());
    }
}
