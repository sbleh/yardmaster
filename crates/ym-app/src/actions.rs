//! All user-invokable commands. Every command must be bound to a default key
//! (see `settings::keymap`) and be rebindable in settings.

use gpui_kit::*;

actions!(
    yardmaster,
    [
        // App
        Quit,
        OpenSettings,
        OpenCommandPalette,
        CheckForUpdates,
        AddRepository,
        CloseRepository,
        // Repo switching (Cmd/Ctrl+1..9 dispatch SwitchToRepo with an index)
        NextRepository,
        PreviousRepository,
        ToggleSidebar,
        // Data
        Refresh,
        Fetch,
        FetchAll,
        LoadMoreCommits,
        ToggleRemoteBranches,
        FocusBranchFilter,
        ToggleBoardView,
        // Branch board
        BoardUp,
        BoardDown,
        BoardLeft,
        BoardRight,
        BoardCheckout,
        BoardCheckoutWithSubmodules,
        BoardOpenPullRequest,
        BoardShowInGraph,
        BoardDeleteBranch,
        BoardMergeInto,
        BoardToggleMine,
        BoardRefreshPullRequests,
        ToggleBranchPatterns,
        FocusBranchPatterns,
        ToggleBranchPatternMode,
        // Graph navigation
        SelectNext,
        SelectPrevious,
        SelectFirst,
        SelectLast,
        PageDown,
        PageUp,
        SelectParent,
        SelectChild,
        ScrollToHead,
        OpenDetails,
        CloseDetails,
        CopyCommitHash,
        CopyCommitSubject,
        // Find
        Find,
        FindNext,
        FindPrevious,
        // Details / diff
        NextFile,
        PreviousFile,
        ToggleDiffLayout,
        // Common git actions on the selection
        CheckoutSelected,
        CheckoutWithSubmodules,
        CheckoutEverywhere,
        CheckoutDefaultBranches,
        CheckoutDefaultBranchesEverywhere,
        CreateBranchAtSelected,
        MergeSelectedIntoCurrent,
        CreateTagAtSelected,
        Pull,
        PullWithSubmodules,
        PullAll,
        Push,
        StashChanges,
        OpenContextMenu,
    ]
);

/// Switch to the repository at `index` (0-based) in the repo list.
#[derive(Clone, PartialEq, Debug, serde::Deserialize, schemars::JsonSchema, Action)]
#[action(namespace = yardmaster)]
pub struct SwitchToRepo {
    pub index: usize,
}

pub fn init(cx: &mut App) {
    cx.on_action(|_: &Quit, cx| cx.quit());
}
