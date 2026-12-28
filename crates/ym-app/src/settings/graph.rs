//! Graph view settings (owned by the graph view work stream).

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum EdgeStyle {
    Rounded,
    Angular,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum DateFormat {
    /// "3 Dec 2026 14:05"
    DateTime,
    /// "3 Dec 2026"
    Date,
    /// "2 hours ago"
    Relative,
    /// "2026-12-03 14:05"
    Iso,
}

/// Where the commit details panel docks.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum DetailsPosition {
    Bottom,
    Right,
}

/// How the details panel lists changed files.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum FileViewMode {
    Tree,
    List,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct GraphSettings {
    pub edge_style: EdgeStyle,
    /// Lane colours as `#rrggbb`.
    pub colors: Vec<String>,
    pub row_height: f32,
    pub lane_width: f32,
    pub date_format: DateFormat,
    pub use_author_date: bool,
    pub initial_load_commits: usize,
    pub load_more_commits: usize,
    pub show_remote_branches: bool,
    pub show_tags: bool,
    pub show_stashes: bool,
    /// Badge commits that move a submodule pointer (off: too noisy in busy repos).
    pub show_submodule_updates: bool,
    pub show_uncommitted_changes: bool,
    pub show_untracked_files: bool,
    pub first_parent_only: bool,
    pub order: ym_core::CommitOrder,
    pub mute_merge_commits: bool,
    pub mute_non_head_ancestors: bool,
    pub show_date_column: bool,
    pub show_author_column: bool,
    pub show_commit_column: bool,
    pub diff_context_lines: u32,
    pub diff_side_by_side: bool,
    /// Syntax highlighting in the diff viewer.
    pub diff_syntax_highlight: bool,
    /// Dock position of the commit details panel.
    pub details_position: DetailsPosition,
    /// Height (bottom) or width (right) of the details panel in px.
    pub details_size: f32,
    pub file_view: FileViewMode,
    /// Fixed graph column width; `None` = automatic (capped at 1/3 of the view).
    pub graph_column_width: Option<f32>,
    pub date_column_width: f32,
    pub author_column_width: f32,
    pub commit_column_width: f32,
    /// Show `main` and `origin/main` as one badge when they point at the same commit.
    pub combine_local_and_remote_refs: bool,
    /// Load more commits automatically when scrolling near the end.
    pub auto_load_more: bool,
    pub find_case_sensitive: bool,
    pub find_regex: bool,
    /// Defaults of the git action dialogs (merge, push, …).
    pub dialogs: DialogDefaults,
}

/// `git reset` mode offered first in the reset dialog.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum ResetModeSetting {
    Soft,
    Mixed,
    Hard,
}

/// Initial state of the options in the git action dialogs. Options the user
/// changes in a dialog are remembered here (except destructive ones such as
/// force-delete or force-push, which always start unchecked unless set here).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct DialogDefaults {
    /// Merge: create a merge commit even when a fast-forward is possible (`--no-ff`).
    pub merge_no_ff: bool,
    /// Merge: squash the merged commits into one (`--squash`).
    pub merge_squash: bool,
    /// Merge: stop before committing (`--no-commit`).
    pub merge_no_commit: bool,
    /// Create branch: check the new branch out.
    pub create_branch_checkout: bool,
    /// Delete branch: force (`-D`) even when not fully merged.
    pub delete_branch_force: bool,
    /// Push branch: set the upstream (`--set-upstream`).
    pub push_set_upstream: bool,
    /// Push branch: `--force-with-lease`.
    pub push_force_with_lease: bool,
    /// Checking out a commit asks for confirmation (detached HEAD).
    pub confirm_detached_checkout: bool,
    /// Create tag: annotated (with a message) instead of lightweight.
    pub tag_annotated: bool,
    /// Create tag: push it to the default remote afterwards.
    pub tag_push: bool,
    /// Delete tag: also delete it on the remote(s).
    pub delete_tag_on_remote: bool,
    /// Apply / pop stash: restore the index too (`--index`).
    pub stash_reinstate_index: bool,
    /// Stash changes: include untracked files.
    pub stash_include_untracked: bool,
    /// Cherry-pick: record the origin (`-x`).
    pub cherry_pick_record_origin: bool,
    /// Cherry-pick: don't commit (`--no-commit`).
    pub cherry_pick_no_commit: bool,
    /// Reset current branch: preselected mode.
    pub reset_mode: ResetModeSetting,
    /// Pull: also pull every submodule that is on a branch with an upstream
    /// (plain Pull behaves like "Pull incl. Submodules").
    pub pull_submodules: bool,
    /// Checkout branch: also check it out in submodules that have it.
    pub checkout_submodules: bool,
    /// Checkout branch: also check it out in the other repositories of the list.
    pub checkout_other_repos: bool,
    /// Checkout in submodules / other repositories: create a local tracking
    /// branch when only `<remote>/<name>` exists.
    pub checkout_create_tracking: bool,
    /// Checkout in submodules / other repositories: when a repository
    /// doesn't have the branch, check out its default branch instead of
    /// skipping it.
    pub checkout_fallback_default: bool,
}

impl Default for DialogDefaults {
    fn default() -> Self {
        Self {
            merge_no_ff: true,
            merge_squash: false,
            merge_no_commit: false,
            create_branch_checkout: true,
            delete_branch_force: false,
            push_set_upstream: true,
            push_force_with_lease: false,
            confirm_detached_checkout: true,
            tag_annotated: true,
            tag_push: false,
            delete_tag_on_remote: false,
            stash_reinstate_index: false,
            stash_include_untracked: true,
            cherry_pick_record_origin: false,
            cherry_pick_no_commit: false,
            reset_mode: ResetModeSetting::Mixed,
            pull_submodules: false,
            checkout_submodules: false,
            checkout_other_repos: false,
            checkout_create_tracking: true,
            checkout_fallback_default: false,
        }
    }
}

impl Default for GraphSettings {
    fn default() -> Self {
        Self {
            edge_style: EdgeStyle::Rounded,
            colors: [
                "#0085d9", "#d9008f", "#00d90a", "#d98500", "#a300d9", "#ff0000", "#00d9cc",
                "#e138e8", "#85d900", "#dc5b23", "#6f24d6", "#ffcc00",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            row_height: 28.0,
            lane_width: 16.0,
            date_format: DateFormat::DateTime,
            use_author_date: true,
            initial_load_commits: 500,
            load_more_commits: 500,
            show_remote_branches: true,
            show_tags: true,
            show_stashes: true,
            show_submodule_updates: false,
            show_uncommitted_changes: true,
            show_untracked_files: true,
            first_parent_only: false,
            order: ym_core::CommitOrder::Date,
            mute_merge_commits: true,
            mute_non_head_ancestors: false,
            show_date_column: true,
            show_author_column: true,
            show_commit_column: true,
            diff_context_lines: 3,
            diff_side_by_side: false,
            diff_syntax_highlight: true,
            details_position: DetailsPosition::Bottom,
            details_size: 320.0,
            file_view: FileViewMode::Tree,
            graph_column_width: None,
            date_column_width: 150.0,
            author_column_width: 150.0,
            commit_column_width: 84.0,
            combine_local_and_remote_refs: true,
            auto_load_more: true,
            find_case_sensitive: false,
            find_regex: false,
            dialogs: DialogDefaults::default(),
        }
    }
}
