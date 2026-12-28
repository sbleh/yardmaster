//! Default keybindings + user overrides (owned by the workspace work stream).
//!
//! `secondary` maps to Cmd on macOS and Ctrl elsewhere.
//!
//! Every action in [`crate::actions`] has an entry in [`commands`]: its display
//! name, category, default keystrokes and key context. User overrides from
//! [`Settings::keybindings`](super::Settings) replace the defaults of an action.
//! [`apply`] rebuilds the whole keymap (the gpui-component bindings captured at
//! start-up + ours) so changes in the settings take effect immediately.

use std::rc::Rc;

use gpui_kit::component::kbd::Kbd;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

use crate::actions::*;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct KeybindingOverride {
    /// Command id, e.g. `yardmaster::Fetch` (see [`CommandDef::id`]).
    pub action: String,
    /// Keystrokes, e.g. `secondary-shift-f`. Empty = unbound.
    pub keystrokes: String,
    /// Optional key context, e.g. `GraphView`. `None` = the command's default context.
    pub context: Option<String>,
}

/// Key context used for commands that act on the focused commit graph.
/// Excludes text inputs so typing in the find box never triggers them.
pub const GRAPH_CONTEXT: &str = "GraphView && !Input";
pub const BOARD_CONTEXT: &str = "BoardView && !Input";

/// One rebindable command.
pub struct CommandDef {
    /// Stable id stored in settings: the action name, plus `#n` for
    /// parameterised actions (`yardmaster::SwitchToRepo#0`).
    pub id: String,
    pub label: SharedString,
    pub category: &'static str,
    pub defaults: Vec<&'static str>,
    pub context: Option<&'static str>,
    pub build: Rc<dyn Fn() -> Box<dyn Action>>,
    /// Hidden from the command palette (e.g. graph navigation keys).
    pub palette: bool,
}

impl CommandDef {
    pub fn action(&self) -> Box<dyn Action> {
        (self.build)()
    }
}

fn def<A: Action + Clone>(
    action: A,
    label: &str,
    category: &'static str,
    defaults: &[&'static str],
    context: Option<&'static str>,
) -> CommandDef {
    let id = action.name().to_string();
    CommandDef {
        id,
        label: label.to_string().into(),
        category,
        defaults: defaults.to_vec(),
        context,
        build: Rc::new(move || action.boxed_clone()),
        palette: true,
    }
}

/// All rebindable commands in display order.
pub fn commands() -> Vec<CommandDef> {
    let g = Some(GRAPH_CONTEXT);
    let b = Some(BOARD_CONTEXT);
    let mut list = vec![
        def(Quit, "Quit", "Application", &["secondary-q"], None),
        def(
            OpenSettings,
            "Open Settings",
            "Application",
            &["secondary-,"],
            None,
        ),
        def(
            OpenCommandPalette,
            "Command Palette",
            "Application",
            &["secondary-shift-p", "f1"],
            None,
        ),
        def(
            CheckForUpdates,
            "Check for Updates…",
            "Application",
            &["secondary-alt-u"],
            None,
        ),
        def(
            AddRepository,
            "Add Repository…",
            "Repositories",
            &["secondary-o"],
            None,
        ),
        def(
            CloseRepository,
            "Remove Repository from List",
            "Repositories",
            &["secondary-w"],
            None,
        ),
        def(
            NextRepository,
            "Next Repository",
            "Repositories",
            &["secondary-]", "ctrl-tab"],
            None,
        ),
        def(
            PreviousRepository,
            "Previous Repository",
            "Repositories",
            &["secondary-[", "ctrl-shift-tab"],
            None,
        ),
        def(
            ToggleSidebar,
            "Toggle Sidebar",
            "View",
            &["secondary-b"],
            None,
        ),
        def(
            Refresh,
            "Refresh",
            "Repository",
            &["secondary-r", "f5"],
            None,
        ),
        def(Fetch, "Fetch", "Repository", &["secondary-shift-f"], None),
        def(
            FetchAll,
            "Fetch All Repositories",
            "Repository",
            &["secondary-alt-shift-f"],
            None,
        ),
        def(
            LoadMoreCommits,
            "Load More Commits",
            "Repository",
            &["secondary-shift-end"],
            None,
        ),
        def(
            ToggleRemoteBranches,
            "Toggle Remote Branches",
            "View",
            &["secondary-shift-r"],
            None,
        ),
        def(
            FocusBranchFilter,
            "Filter Branches…",
            "View",
            &["secondary-shift-b"],
            None,
        ),
        def(
            ToggleBoardView,
            "Toggle Graph / Branch Board",
            "View",
            &["secondary-shift-v"],
            None,
        ),
        def(
            ToggleBranchPatterns,
            "Toggle Branch Pattern Filter",
            "View",
            &["secondary-alt-b"],
            None,
        ),
        def(
            FocusBranchPatterns,
            "Edit Branch Patterns…",
            "View",
            &["secondary-alt-shift-b"],
            None,
        ),
        def(
            ToggleBranchPatternMode,
            "Branch Patterns: Show Only / Hide Matches",
            "View",
            &["secondary-alt-x"],
            None,
        ),
        def(
            SelectNext,
            "Select Next Commit",
            "Navigation",
            &["down", "j"],
            g,
        ),
        def(
            SelectPrevious,
            "Select Previous Commit",
            "Navigation",
            &["up", "k"],
            g,
        ),
        def(
            SelectFirst,
            "Select First Commit",
            "Navigation",
            &["home"],
            g,
        ),
        def(SelectLast, "Select Last Commit", "Navigation", &["end"], g),
        def(PageDown, "Page Down", "Navigation", &["pagedown"], g),
        def(PageUp, "Page Up", "Navigation", &["pageup"], g),
        def(
            SelectParent,
            "Select Parent Commit",
            "Navigation",
            &["secondary-down"],
            g,
        ),
        def(
            SelectChild,
            "Select Child Commit",
            "Navigation",
            &["secondary-up"],
            g,
        ),
        def(
            ScrollToHead,
            "Scroll to HEAD",
            "Navigation",
            &["secondary-h"],
            None,
        ),
        def(
            OpenDetails,
            "Open Commit Details",
            "Navigation",
            &["enter"],
            g,
        ),
        def(CloseDetails, "Close Details", "Navigation", &["escape"], g),
        def(
            CopyCommitHash,
            "Copy Commit Hash",
            "Commit",
            &["secondary-c"],
            g,
        ),
        def(
            CopyCommitSubject,
            "Copy Commit Subject",
            "Commit",
            &["secondary-shift-c"],
            g,
        ),
        def(Find, "Find", "Find", &["secondary-f"], None),
        def(FindNext, "Find Next", "Find", &["f3", "secondary-g"], None),
        def(
            FindPrevious,
            "Find Previous",
            "Find",
            &["shift-f3", "secondary-shift-g"],
            None,
        ),
        def(
            NextFile,
            "Next File",
            "Details",
            &["alt-down"],
            Some("GraphView"),
        ),
        def(
            PreviousFile,
            "Previous File",
            "Details",
            &["alt-up"],
            Some("GraphView"),
        ),
        def(
            ToggleDiffLayout,
            "Toggle Diff Layout",
            "Details",
            &["secondary-shift-d"],
            Some("GraphView"),
        ),
        def(
            CheckoutSelected,
            "Checkout Selected…",
            "Git",
            &["c", "secondary-shift-o"],
            g,
        ),
        def(
            CheckoutWithSubmodules,
            "Checkout Selected incl. Submodules",
            "Git",
            &["shift-c", "secondary-alt-o"],
            g,
        ),
        def(
            CheckoutEverywhere,
            "Checkout Selected in All Repositories",
            "Git",
            &["alt-c", "secondary-alt-shift-o"],
            g,
        ),
        def(
            CheckoutDefaultBranches,
            "Check Out Default Branches (Repository + Submodules)…",
            "Git",
            &["secondary-alt-d"],
            None,
        ),
        def(
            CheckoutDefaultBranchesEverywhere,
            "Check Out Default Branches in All Repositories…",
            "Git",
            &["secondary-alt-shift-d"],
            None,
        ),
        def(
            CreateBranchAtSelected,
            "Create Branch at Selected…",
            "Git",
            &["b", "secondary-shift-n"],
            g,
        ),
        def(
            MergeSelectedIntoCurrent,
            "Merge Selected into Current Branch…",
            "Git",
            &["m", "secondary-shift-m"],
            g,
        ),
        def(
            CreateTagAtSelected,
            "Create Tag at Selected…",
            "Git",
            &["t", "secondary-shift-t"],
            g,
        ),
        def(Pull, "Pull", "Git", &["secondary-shift-l"], None),
        def(
            PullWithSubmodules,
            "Pull incl. Submodules",
            "Git",
            &["secondary-alt-shift-l"],
            None,
        ),
        def(
            PullAll,
            "Pull All Repositories (incl. Submodules)",
            "Git",
            // ⌃⌥⇧⌘L on macOS; elsewhere Ctrl is the primary modifier, so
            // ctrl-alt-shift-l is already "pull incl. submodules".
            &[if cfg!(target_os = "macos") {
                "ctrl-secondary-alt-shift-l"
            } else {
                "secondary-alt-shift-a"
            }],
            None,
        ),
        def(Push, "Push…", "Git", &["secondary-shift-u"], None),
        def(
            StashChanges,
            "Stash Changes…",
            "Git",
            &["secondary-shift-s"],
            None,
        ),
        def(
            OpenContextMenu,
            "Show Context Menu for Selected",
            "Git",
            &["shift-f10", "menu", "."],
            g,
        ),
        def(BoardUp, "Board: Previous Card", "Board", &["up", "k"], b),
        def(BoardDown, "Board: Next Card", "Board", &["down", "j"], b),
        def(BoardLeft, "Board: Column Left", "Board", &["left", "h"], b),
        def(
            BoardRight,
            "Board: Column Right",
            "Board",
            &["right", "l"],
            b,
        ),
        def(
            BoardCheckout,
            "Board: Check Out Branch",
            "Board",
            &["enter", "c"],
            b,
        ),
        def(
            BoardCheckoutWithSubmodules,
            "Board: Check Out Branch incl. Submodules",
            "Board",
            &["shift-enter", "shift-c"],
            b,
        ),
        def(
            BoardOpenPullRequest,
            "Board: Open Pull Request",
            "Board",
            &["o"],
            b,
        ),
        def(BoardShowInGraph, "Board: Show in Graph", "Board", &["g"], b),
        def(
            BoardMergeInto,
            "Board: Merge Into the Next Pinned Branch…",
            "Board",
            &["shift-m"],
            b,
        ),
        def(
            BoardDeleteBranch,
            "Board: Delete Branch…",
            "Board",
            &["d", "delete", "backspace"],
            b,
        ),
        def(
            BoardToggleMine,
            "Board: Only My Branches",
            "Board",
            &["m"],
            b,
        ),
        def(
            BoardRefreshPullRequests,
            "Board: Reload Pull Requests",
            "Board",
            &["p"],
            b,
        ),
    ];
    for (index, keys) in [
        "secondary-1",
        "secondary-2",
        "secondary-3",
        "secondary-4",
        "secondary-5",
        "secondary-6",
        "secondary-7",
        "secondary-8",
        "secondary-9",
    ]
    .into_iter()
    .enumerate()
    {
        let action = SwitchToRepo { index };
        let mut d = def(
            action,
            &format!("Switch to Repository {}", index + 1),
            "Repositories",
            &[keys],
            None,
        );
        d.id = format!("{}#{index}", d.id);
        // The palette lists repositories by name instead.
        d.palette = false;
        list.push(d);
    }
    for d in &mut list {
        if d.category == "Navigation" && d.context.is_some() {
            d.palette = false;
        }
    }
    list
}

/// The keystrokes in effect for a command: user override or defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct EffectiveBinding {
    pub id: String,
    pub keystrokes: Vec<String>,
    pub context: Option<String>,
    pub overridden: bool,
}

#[cfg(test)]
pub fn effective_bindings(overrides: &[KeybindingOverride]) -> Vec<EffectiveBinding> {
    commands()
        .into_iter()
        .map(|c| effective_for(&c, overrides))
        .collect()
}

pub fn effective_for(c: &CommandDef, overrides: &[KeybindingOverride]) -> EffectiveBinding {
    match overrides.iter().rev().find(|o| o.action == c.id) {
        Some(o) => EffectiveBinding {
            id: c.id.clone(),
            keystrokes: if o.keystrokes.trim().is_empty() {
                Vec::new()
            } else {
                vec![o.keystrokes.trim().to_string()]
            },
            context: o.context.clone().or(c.context.map(String::from)),
            overridden: true,
        },
        None => EffectiveBinding {
            id: c.id.clone(),
            keystrokes: c.defaults.iter().map(|s| s.to_string()).collect(),
            context: c.context.map(String::from),
            overridden: false,
        },
    }
}

/// Ids of commands whose keystrokes collide with `binding` (same keystroke in an
/// overlapping context).
pub fn conflicts_with(binding: &EffectiveBinding, all: &[EffectiveBinding]) -> Vec<String> {
    let norm = |s: &str| normalize(s);
    all.iter()
        .filter(|o| o.id != binding.id)
        .filter(|o| {
            let overlap = match (&o.context, &binding.context) {
                (Some(a), Some(b)) => a == b,
                _ => true,
            };
            overlap
                && o.keystrokes
                    .iter()
                    .any(|k| binding.keystrokes.iter().any(|b| norm(b) == norm(k)))
        })
        .map(|o| o.id.clone())
        .collect()
}

fn normalize(keys: &str) -> String {
    let secondary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    keys.split_whitespace()
        .map(|k| {
            let mut parts: Vec<String> = k
                .split('-')
                .map(|p| {
                    let p = p.to_ascii_lowercase();
                    if p == "secondary" {
                        secondary.to_string()
                    } else {
                        p
                    }
                })
                .collect();
            let key = parts.pop().unwrap_or_default();
            parts.sort();
            parts.push(key);
            parts.join("-")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Key bindings registered by gpui-component before ours; restored on every rebuild.
struct BaseBindings(Vec<KeyBinding>);
impl Global for BaseBindings {}

pub fn init(cx: &mut App) {
    let base: Vec<KeyBinding> = cx.key_bindings().borrow().bindings().cloned().collect();
    cx.set_global(BaseBindings(base));
    apply(cx);
    cx.observe_global::<super::Settings>(|cx| {
        let overrides = super::Settings::get(cx).keybindings.clone();
        if cx
            .try_global::<AppliedOverrides>()
            .is_none_or(|a| a.0 != overrides)
        {
            apply(cx);
        }
    })
    .detach();
}

struct AppliedOverrides(Vec<KeybindingOverride>);
impl Global for AppliedOverrides {}

/// Rebuild the keymap from the base bindings, our defaults and the overrides.
pub fn apply(cx: &mut App) {
    let overrides = super::Settings::get(cx).keybindings.clone();
    let base = cx
        .try_global::<BaseBindings>()
        .map(|b| b.0.clone())
        .unwrap_or_default();
    let mut bindings = base;
    for c in commands() {
        let eff = effective_for(&c, &overrides);
        let predicate = eff
            .context
            .as_deref()
            .and_then(|ctx| KeyBindingContextPredicate::parse(ctx).ok())
            .map(Rc::new);
        for keys in &eff.keystrokes {
            match KeyBinding::load(keys, c.action(), predicate.clone(), false, None, cx) {
                Ok(b) => bindings.push(b),
                Err(err) => log::warn!("invalid keybinding {keys:?} for {}: {err}", c.id),
            }
        }
    }
    cx.clear_key_bindings();
    cx.bind_keys(bindings);
    log::info!(
        "keymap applied: {} bindings",
        cx.key_bindings().borrow().bindings().len()
    );
    cx.set_global(AppliedOverrides(overrides));
}

/// Parse a stored keystroke sequence (`secondary-shift-f`) for display.
pub fn parse_keystrokes(keys: &str, cx: &App) -> Vec<Keystroke> {
    let os = cx.platform_info().os;
    keys.split_whitespace()
        .filter_map(|k| Keystroke::parse_with_os(k, os).ok())
        .collect()
}

/// Serialise a recorded keystroke, using `secondary-` for the platform's
/// primary modifier so settings stay portable.
pub fn keystroke_to_string(k: &Keystroke) -> String {
    let m = &k.modifiers;
    let mac = cfg!(target_os = "macos");
    let mut parts: Vec<&str> = Vec::new();
    let secondary = if mac { m.platform } else { m.control };
    if secondary {
        parts.push("secondary");
    }
    if m.control && mac {
        parts.push("ctrl");
    }
    if m.alt {
        parts.push("alt");
    }
    if m.shift {
        parts.push("shift");
    }
    if m.platform && !mac {
        parts.push("cmd");
    }
    if m.function {
        parts.push("fn");
    }
    let mut s = parts.join("-");
    if !s.is_empty() {
        s.push('-');
    }
    s.push_str(&k.key);
    s
}

/// Human-readable form of a stored keystroke sequence ("Ctrl+Shift+F").
pub fn display_keystrokes(keys: &str, cx: &App) -> String {
    parse_keystrokes(keys, cx)
        .iter()
        .map(Kbd::format)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The first effective binding of `action`, as a [`Kbd`] for tooltips, menus
/// and the palette. Works regardless of focus/context.
pub fn kbd_for(action: &dyn Action, cx: &App) -> Option<Kbd> {
    let keys = shortcut_for(action, cx)?;
    let strokes = parse_keystrokes(&keys, cx);
    let first = strokes.into_iter().next()?;
    Some(Kbd::new(first))
}

/// Display text of the first effective binding of `action` ("Ctrl+Shift+F").
pub fn shortcut_text(action: &dyn Action, cx: &App) -> Option<String> {
    shortcut_for(action, cx).map(|k| display_keystrokes(&k, cx))
}

fn shortcut_for(action: &dyn Action, cx: &App) -> Option<String> {
    let overrides = &super::Settings::get(cx).keybindings;
    commands()
        .into_iter()
        .find(|c| c.action().partial_eq(action))
        .and_then(|c| effective_for(&c, overrides).keystrokes.into_iter().next())
}

/// "Label (Ctrl+R)" for tooltips.
pub fn with_shortcut(label: &str, action: &dyn Action, cx: &App) -> SharedString {
    match shortcut_text(action, cx) {
        Some(k) => format!("{label}  ({k})").into(),
        None => label.to_string().into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn default_bindings_do_not_conflict() {
        let all = effective_bindings(&[]);
        for b in &all {
            let c = conflicts_with(b, &all);
            assert!(c.is_empty(), "{} conflicts with {c:?}", b.id);
        }
    }

    #[::core::prelude::v1::test]
    fn git_actions_have_single_key_defaults() {
        let all = effective_bindings(&[]);
        let keys = |id: &str| {
            all.iter()
                .find(|b| b.id == id)
                .map(|b| b.keystrokes.clone())
                .unwrap_or_default()
        };
        assert!(keys("yardmaster::MergeSelectedIntoCurrent").contains(&"m".to_string()));
        assert!(keys("yardmaster::OpenContextMenu").contains(&"shift-f10".to_string()));
    }

    #[::core::prelude::v1::test]
    fn multi_repo_actions_have_defaults_without_conflicts() {
        let all = effective_bindings(&[]);
        for (id, key) in [
            ("yardmaster::PullWithSubmodules", "secondary-alt-shift-l"),
            #[cfg(target_os = "macos")]
            ("yardmaster::PullAll", "ctrl-secondary-alt-shift-l"),
            #[cfg(not(target_os = "macos"))]
            ("yardmaster::PullAll", "secondary-alt-shift-a"),
            ("yardmaster::CheckoutWithSubmodules", "shift-c"),
            ("yardmaster::CheckoutWithSubmodules", "secondary-alt-o"),
            ("yardmaster::CheckoutEverywhere", "alt-c"),
            ("yardmaster::CheckoutEverywhere", "secondary-alt-shift-o"),
            ("yardmaster::CheckoutDefaultBranches", "secondary-alt-d"),
            (
                "yardmaster::CheckoutDefaultBranchesEverywhere",
                "secondary-alt-shift-d",
            ),
        ] {
            let b = all.iter().find(|b| b.id == id).expect(id);
            assert!(b.keystrokes.iter().any(|k| k == key), "{id}: {key}");
            assert!(conflicts_with(b, &all).is_empty(), "{id} conflicts");
        }
    }
}
