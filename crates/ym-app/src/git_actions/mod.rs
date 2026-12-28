//! Git actions UI: the dialogs behind every context-menu item / shortcut and
//! the flow that runs an action (progress toast, success toast, failure and
//! conflict dialogs, selecting the affected commit afterwards).
//!
//! * [`form`]     — declarative form dialog (inputs, checkboxes, radios).
//! * [`validate`] — branch / tag name validation.
//!
//! Every entry point takes a [`GitCtx`] (the repository model plus, when
//! known, the graph view to select the result in) and opens a dialog or runs
//! the action directly. Menus live in `graph_view::context_menu`.

pub mod form;
pub mod multi;
pub mod validate;

use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_core::{HeadState, RefKind, RepoOperation, RepoSnapshot};
use ym_git::{GitAction, MergeOptions, PushOptions, ResetMode};

use crate::graph_view::GraphView;
use crate::repo_model::{ActionFailure, RepoModel};
use crate::settings::Settings;
use crate::settings::graph::{DialogDefaults, ResetModeSetting};
use form::{FormSpec, TextRule, Tone};

/// The repository an action runs in, and the graph view showing it.
#[derive(Clone)]
pub struct GitCtx {
    pub model: Entity<RepoModel>,
    pub view: Option<WeakEntity<GraphView>>,
}

/// What to select in the graph once an action succeeded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum After {
    Nothing,
    /// A branch / tag by short name.
    SelectRef(String),
    SelectHead,
    /// A commit by id (what `SelectHead` resolves to once the actions are done,
    /// so a graph built from a snapshot predating them is not mistaken for it).
    SelectCommit(String),
}

impl GitCtx {
    pub fn new(model: Entity<RepoModel>, view: Option<WeakEntity<GraphView>>) -> Self {
        Self { model, view }
    }

    fn snapshot(&self, cx: &App) -> Option<Arc<RepoSnapshot>> {
        self.model.read(cx).snapshot.clone()
    }

    /// The current branch name, if HEAD is on a branch.
    pub fn head_branch(&self, cx: &App) -> Option<String> {
        self.model.read(cx).head_branch().map(str::to_string)
    }

    /// "dev" or "HEAD" (detached) for labels.
    fn head_label(&self, cx: &App) -> String {
        self.head_branch(cx).unwrap_or_else(|| "HEAD".into())
    }

    fn info(&self, cx: &App) -> RepoInfo {
        RepoInfo::new(self.snapshot(cx).as_deref())
    }
}

/// Names and tracking info derived from the snapshot.
#[derive(Default)]
pub struct RepoInfo {
    pub locals: Vec<String>,
    pub remote_branches: Vec<String>,
    pub tags: Vec<String>,
    pub remotes: Vec<String>,
    /// (local, upstream short name, gone)
    pub upstreams: Vec<(String, String, bool)>,
    pub head: Option<String>,
    pub operation: Option<RepoOperation>,
    pub dirty: bool,
}

impl RepoInfo {
    pub fn new(s: Option<&RepoSnapshot>) -> Self {
        let Some(s) = s else {
            return Self::default();
        };
        let mut info = RepoInfo {
            remotes: s.remotes.iter().map(|r| r.name.clone()).collect(),
            head: match &s.head {
                HeadState::Branch { name, .. } => Some(name.clone()),
                _ => None,
            },
            operation: s.operation,
            dirty: s.status.as_ref().is_some_and(|st| !st.is_clean()),
            ..Default::default()
        };
        for r in &s.refs {
            match &r.kind {
                RefKind::LocalBranch => {
                    info.locals.push(r.name.clone());
                    if let Some(u) = &r.upstream {
                        info.upstreams
                            .push((r.name.clone(), u.name.clone(), u.gone));
                    }
                }
                RefKind::RemoteBranch { .. } => info.remote_branches.push(r.name.clone()),
                RefKind::Tag { .. } => info.tags.push(r.name.clone()),
            }
        }
        info
    }

    /// Upstream of `branch` as (remote, branch on the remote), if set and present.
    pub fn upstream(&self, branch: &str) -> Option<(String, String)> {
        let (_, u, gone) = self.upstreams.iter().find(|(l, _, _)| l == branch)?;
        if *gone {
            return None;
        }
        self.split_remote(u)
    }

    /// `origin/feature/x` → (`origin`, `feature/x`), using the known remotes.
    pub fn split_remote(&self, name: &str) -> Option<(String, String)> {
        self.remotes
            .iter()
            .filter(|r| {
                name.len() > r.len() + 1
                    && name.starts_with(r.as_str())
                    && name.as_bytes()[r.len()] == b'/'
            })
            .max_by_key(|r| r.len())
            .map(|r| (r.clone(), name[r.len() + 1..].to_string()))
            .or_else(|| {
                name.split_once('/')
                    .map(|(a, b)| (a.to_string(), b.to_string()))
            })
    }

    /// Remote to push `branch` to: its upstream's remote, else `origin`, else the first.
    pub fn push_remote(&self, branch: &str) -> Option<String> {
        if let Some((r, _)) = self.upstream(branch) {
            return Some(r);
        }
        if self.remotes.iter().any(|r| r == "origin") {
            return Some("origin".into());
        }
        self.remotes.first().cloned()
    }

    pub fn is_head(&self, branch: &str) -> bool {
        self.head.as_deref() == Some(branch)
    }
}

// ---------------------------------------------------------------------------
// Running actions
// ---------------------------------------------------------------------------

/// Notification id for the per-repo progress / result toast.
pub(crate) struct ActionToast;

/// Run `actions` one after another (stopping at the first failure) with a
/// progress toast, then a success toast or a failure / conflict dialog.
pub fn run(ctx: &GitCtx, actions: Vec<GitAction>, after: After, window: &mut Window, cx: &mut App) {
    if actions.is_empty() {
        return;
    }
    if ctx.model.read(cx).is_running_action() {
        window.push_notification(
            Notification::warning("Another git action is still running in this repository."),
            cx,
        );
        return;
    }
    let key = ctx.model.entity_id().as_u64() as usize;
    let ctx = ctx.clone();
    window
        .spawn(cx, async move |cx| {
            let mut last_output = None;
            // The branch an earlier action of this batch checked out: the model
            // may not have reloaded yet, so it would still report the old HEAD.
            let mut checked_out: Option<String> = None;
            for action in &actions {
                let started = cx.update(|window, cx| {
                    let head = ctx.head_branch(cx);
                    let title = action.title_with_head(head.as_deref());
                    window.remove_notification1::<ActionToast>(key, cx);
                    window.push_notification(progress_toast(title, action.is_network(), key), cx);
                    ctx.model
                        .update(cx, |m, cx| m.run_action_detailed(action.clone(), cx))
                });
                let Ok(task) = started else { return };
                let head = checked_out
                    .clone()
                    .or_else(|| cx.update(|_, cx| ctx.head_branch(cx)).ok().flatten());
                match task.await {
                    Ok(out) => {
                        if let GitAction::CheckoutBranch { name } = action {
                            checked_out = Some(name.clone());
                        }
                        last_output = Some((action.clone(), head, out))
                    }
                    Err(failure) => {
                        let ctx = ctx.clone();
                        let action = action.clone();
                        let repo = cx.update(|_, cx| ctx.model.read(cx).repo.clone());
                        let Ok(repo) = repo else { return };
                        // Conflicts: list the files (and whether a merge can be aborted).
                        let (paths, op) = if failure.conflict {
                            cx.background_spawn(async move {
                                (
                                    repo.conflicted_paths().unwrap_or_default(),
                                    repo.operation(),
                                )
                            })
                            .await
                        } else {
                            (Vec::new(), None)
                        };
                        cx.update(|window, cx| {
                            window.remove_notification1::<ActionToast>(key, cx);
                            if failure.conflict {
                                conflict_dialog(
                                    &ctx,
                                    &action,
                                    head.as_deref(),
                                    &failure,
                                    paths,
                                    op,
                                    window,
                                    cx,
                                );
                            } else {
                                error_dialog(&action, head.as_deref(), &failure, window, cx);
                            }
                        })
                        .ok();
                        return;
                    }
                }
            }
            let after = match after {
                After::SelectHead => {
                    let repo = cx.update(|_, cx| ctx.model.read(cx).repo.clone());
                    match repo {
                        Ok(repo) => cx
                            .background_spawn(async move { repo.head_commit() })
                            .await
                            .ok()
                            .flatten()
                            .map_or(After::SelectHead, After::SelectCommit),
                        Err(_) => After::SelectHead,
                    }
                }
                other => other,
            };
            cx.update(|window, cx| {
                window.remove_notification1::<ActionToast>(key, cx);
                if let Some((action, head, out)) = last_output {
                    let up_to_date =
                        matches!(action, GitAction::Merge { .. } | GitAction::Pull { .. })
                            && (out.stdout.contains("Already up to date")
                                || out.stdout.contains("Already up-to-date"));
                    let msg = if up_to_date {
                        "Already up to date — nothing to merge".to_string()
                    } else {
                        done_message(&action, head.as_deref())
                    };
                    window
                        .push_notification(Notification::success(msg).id1::<ActionToast>(key), cx);
                }
                if after != After::Nothing
                    && let Some(view) = ctx.view.as_ref().and_then(|v| v.upgrade())
                {
                    view.update(cx, |v, cx| v.select_after_refresh(after.clone(), cx));
                }
            })
            .ok();
        })
        .detach();
}

pub(crate) fn run_one(
    ctx: &GitCtx,
    action: GitAction,
    after: After,
    window: &mut Window,
    cx: &mut App,
) {
    run(ctx, vec![action], after, window, cx);
}

pub(crate) fn progress_toast(title: String, network: bool, key: usize) -> Notification {
    let text: SharedString = format!("{title}…").into();
    Notification::new()
        .id1::<ActionToast>(key)
        .autohide(false)
        .content(move |_, _, cx| {
            h_flex()
                .gap_2()
                .items_center()
                .child(Spinner::new().small().color(cx.theme().primary))
                .child(
                    v_flex()
                        .child(div().text_sm().child(text.clone()))
                        .when(network, |d| {
                            d.child(
                                div()
                                    .text_xs()
                                    .text_color(cx.theme().muted_foreground)
                                    .child("Contacting the remote — this may take a moment"),
                            )
                        }),
                )
                .into_any_element()
        })
}

/// Past-tense summary for the success toast.
pub fn done_message(action: &GitAction, head: Option<&str>) -> String {
    let into = head.unwrap_or("HEAD");
    let short = |id: &str| ym_core::short_oid(id, 8).to_string();
    let r = |s: &str| {
        if s.len() >= 40 && s.bytes().all(|b| b.is_ascii_hexdigit()) {
            short(s)
        } else {
            s.to_string()
        }
    };
    match action {
        GitAction::CheckoutBranch { name } => format!("Checked out {name}"),
        GitAction::CheckoutRemoteBranch {
            remote_branch,
            local,
        } => format!("Checked out {local} (tracking {remote_branch})"),
        GitAction::CheckoutCommit { id } => format!("Checked out {} — HEAD is detached", short(id)),
        GitAction::CreateBranch { name, checkout, .. } => {
            if *checkout {
                format!("Created and checked out {name}")
            } else {
                format!("Created branch {name}")
            }
        }
        GitAction::DeleteBranch { name, .. } => format!("Deleted branch {name}"),
        GitAction::RenameBranch { old, new } => format!("Renamed {old} to {new}"),
        GitAction::DeleteRemoteBranch { remote, name } => format!("Deleted {name} on {remote}"),
        GitAction::Merge { target, options } => {
            if options.no_commit || options.squash && options.no_commit {
                format!(
                    "Merged {} into {into} — review and commit to finish",
                    r(target)
                )
            } else if options.squash {
                format!("Squash-merged {} into {into}", r(target))
            } else {
                format!("Merged {} into {into}", r(target))
            }
        }
        GitAction::MergeAbort => "Merge aborted".into(),
        GitAction::MergeContinue => "Merge committed".into(),
        GitAction::Pull { remote, branch, .. } => format!("Pulled {remote}/{branch} into {into}"),
        GitAction::Push { remote, branch, .. } => format!("Pushed {branch} to {remote}"),
        GitAction::FetchIntoLocal {
            remote,
            remote_branch,
            local_branch,
            ..
        } => format!("Updated {local_branch} from {remote}/{remote_branch}"),
        GitAction::CreateTag { name, .. } => format!("Created tag {name}"),
        GitAction::DeleteTag { name } => format!("Deleted tag {name}"),
        GitAction::PushTag { remote, name } => format!("Pushed tag {name} to {remote}"),
        GitAction::DeleteRemoteTag { remote, name } => format!("Deleted tag {name} on {remote}"),
        GitAction::StashPush { .. } => "Stashed uncommitted changes".into(),
        GitAction::StashApply { index, .. } => format!("Applied stash@{{{index}}}"),
        GitAction::StashPop { index, .. } => format!("Popped stash@{{{index}}}"),
        GitAction::StashDrop { index } => format!("Dropped stash@{{{index}}}"),
        GitAction::StashBranch { index, branch } => {
            format!("Created {branch} from stash@{{{index}}}")
        }
        GitAction::CherryPick { id, .. } => format!("Cherry-picked {}", short(id)),
        GitAction::Revert { id } => format!("Reverted {}", short(id)),
        GitAction::Reset { target, mode } => {
            let m = match mode {
                ResetMode::Soft => "soft",
                ResetMode::Mixed => "mixed",
                ResetMode::Hard => "hard",
            };
            format!("Reset {into} to {} ({m})", r(target))
        }
    }
}

/// Git's output as a selectable code block with a copy button.
pub(crate) fn output_block(id: impl Into<SharedString>, message: &str, cx: &App) -> AnyElement {
    let id: SharedString = id.into();
    let text = message.trim().to_string();
    let md = format!("```\n{}\n```", text.replace("```", "'''"));
    let copy = text.clone();
    v_flex()
        .gap_1()
        .child(
            div()
                .id(id.clone())
                .max_h(px(260.))
                .overflow_y_scroll()
                .rounded(cx.theme().radius)
                .border_1()
                .border_color(cx.theme().border)
                .text_xs()
                .child(TextView::markdown(id.clone(), md).selectable(true)),
        )
        .child(
            h_flex().child(
                Button::new(SharedString::from(format!("{id}-copy")))
                    .label("Copy output")
                    .xsmall()
                    .ghost()
                    .tab_stop(false)
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()))
                    }),
            ),
        )
        .into_any_element()
}

pub(crate) fn error_dialog(
    action: &GitAction,
    head: Option<&str>,
    failure: &ActionFailure,
    window: &mut Window,
    cx: &mut App,
) {
    let title: SharedString = format!("{} failed", action.title_with_head(head)).into();
    let message = failure.message.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        dialog.title(title.clone()).w(px(620.)).child(
            v_flex()
                .gap_3()
                .text_sm()
                .child("Git reported:")
                .child(output_block("action-error-output", &message, cx))
                .child(
                    h_flex().justify_end().child(
                        Button::new("error-close")
                            .label("Close")
                            .primary()
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    ),
                ),
        )
    });
}

#[allow(clippy::too_many_arguments)]
fn conflict_dialog(
    ctx: &GitCtx,
    action: &GitAction,
    head: Option<&str>,
    failure: &ActionFailure,
    paths: Vec<String>,
    op: Option<RepoOperation>,
    window: &mut Window,
    cx: &mut App,
) {
    let can_abort = matches!(action, GitAction::Merge { .. } | GitAction::Pull { .. })
        || op == Some(RepoOperation::Merge);
    let what = action.title_with_head(head);
    let title: SharedString = match action {
        GitAction::Merge { .. } | GitAction::Pull { .. } => "Merge conflicts".into(),
        _ => "Conflicts".into(),
    };
    let n = paths.len();
    let lead: SharedString = if n == 0 {
        format!("{what} stopped because of conflicts.").into()
    } else {
        format!(
            "{what} stopped: {n} file{} {} conflicts.",
            if n == 1 { "" } else { "s" },
            if n == 1 { "has" } else { "have" }
        )
        .into()
    };
    let help: SharedString = if can_abort {
        "Resolve the conflicts in your editor and stage the files, then use Continue merge in \
         the status bar — or abort to return to the state before the merge."
            .into()
    } else {
        "Resolve the conflicts in your editor and stage the files, then commit.".into()
    };
    let message = failure.message.clone();
    let ctx = ctx.clone();
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme().clone();
        let ctx = ctx.clone();
        let mut files = v_flex().gap_0p5();
        for p in paths.iter().take(200) {
            files = files.child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_color(theme.danger)
                            .font_weight(FontWeight::BOLD)
                            .child("U"),
                    )
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .child(p.clone()),
                    ),
            );
        }
        // The safe choice comes first in focus order (Enter keeps the
        // conflicts); rendered right-most.
        let mut buttons = h_flex().flex_row_reverse().justify_end().gap_2();
        buttons = buttons.child(
            Button::new("conflict-keep")
                .label(if can_abort {
                    "Keep and resolve manually"
                } else {
                    "OK"
                })
                .primary()
                .on_click(|_, w, cx| w.close_dialog(cx)),
        );
        if can_abort {
            buttons = buttons.child(
                Button::new("conflict-abort")
                    .label("Abort merge")
                    .danger()
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        run_one(&ctx, GitAction::MergeAbort, After::SelectHead, window, cx);
                    }),
            );
        }
        dialog
            .title(title.clone())
            .w(px(600.))
            .overlay_closable(false)
            .child(
                v_flex()
                    .gap_3()
                    .text_sm()
                    .child(lead.clone())
                    .when(!paths.is_empty(), |d| {
                        d.child(
                            div()
                                .id("conflict-files")
                                .max_h(px(180.))
                                .overflow_y_scroll()
                                .p_2()
                                .rounded(theme.radius)
                                .bg(theme.danger.opacity(0.08))
                                .border_1()
                                .border_color(theme.danger.opacity(0.4))
                                .text_xs()
                                .child(files),
                        )
                    })
                    .child(div().text_color(theme.muted_foreground).child(help.clone()))
                    .child(output_block("conflict-output", &message, cx))
                    .child(buttons),
            )
    });
}

// ---------------------------------------------------------------------------
// Settings helpers
// ---------------------------------------------------------------------------

pub(crate) fn defaults(cx: &App) -> DialogDefaults {
    Settings::get(cx).graph.dialogs.clone()
}

/// Remember dialog choices (only writes when something changed).
pub(crate) fn remember(cx: &mut App, f: impl FnOnce(&mut DialogDefaults)) {
    let mut d = defaults(cx);
    f(&mut d);
    if d != Settings::get(cx).graph.dialogs {
        Settings::update(cx, |s| s.graph.dialogs = d);
    }
}

fn short(id: &str) -> String {
    ym_core::short_oid(id, 8).to_string()
}

// ---------------------------------------------------------------------------
// Checkout
// ---------------------------------------------------------------------------

/// Check out local branch `name`: a small dialog (Enter confirms) with the
/// submodule / other-repository options.
pub fn checkout_branch(ctx: &GitCtx, name: &str, window: &mut Window, cx: &mut App) {
    multi::checkout_branch_dialog(ctx, name, window, cx);
}

pub fn checkout_commit(ctx: &GitCtx, id: &str, subject: &str, window: &mut Window, cx: &mut App) {
    let action = GitAction::CheckoutCommit { id: id.into() };
    if !defaults(cx).confirm_detached_checkout {
        run_one(ctx, action, After::SelectHead, window, cx);
        return;
    }
    let ctx = ctx.clone();
    let spec = FormSpec::new(format!("Check out commit {}?", short(id)), "Checkout")
        .description(format!("“{subject}”"))
        .note(
            "detached",
            "HEAD will be detached: new commits won't belong to any branch until you create one.",
            Tone::Warning,
        )
        .check("always", "Don't ask again for commit checkouts", false);
    form::open(spec, window, cx, move |v, window, cx| {
        if v.check("always") {
            remember(cx, |d| d.confirm_detached_checkout = false);
        }
        run_one(&ctx, action.clone(), After::SelectHead, window, cx);
    });
}

/// Check out a remote branch (`origin/x`): as a new local tracking branch, or,
/// when a local branch of the same name exists, check that out and pull it.
pub fn checkout_remote(ctx: &GitCtx, remote_ref: &str, window: &mut Window, cx: &mut App) {
    multi::checkout_remote_dialog(ctx, remote_ref, window, cx);
}

/// `git checkout <branch>` (skipped when already on it) then `git pull <remote> <branch>`.
pub fn checkout_and_pull(info: &RepoInfo, remote: String, branch: String) -> Vec<GitAction> {
    let mut actions = Vec::new();
    if !info.is_head(&branch) {
        actions.push(GitAction::CheckoutBranch {
            name: branch.clone(),
        });
    }
    actions.push(GitAction::Pull {
        remote,
        branch,
        no_fast_forward: false,
        squash: false,
    });
    actions
}

// ---------------------------------------------------------------------------
// Branches
// ---------------------------------------------------------------------------

/// Create a branch at `at` (commit id or ref name); `at_label` names it in the dialog.
pub fn create_branch(ctx: &GitCtx, at: &str, at_label: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let d = defaults(cx);
    let at = at.to_string();
    let ctx = ctx.clone();
    let head = info.head.clone();
    let spec = FormSpec::new("Create branch", "Create branch")
        .description(format!("New branch at {at_label}."))
        .text(
            "name",
            "Branch name",
            "",
            "e.g. feature/my-change",
            TextRule::RefName {
                existing: info.locals.clone(),
                noun: "branch",
                force_key: Some("force"),
            },
        )
        .check(
            "force",
            "Replace the existing branch (moves it here)",
            false,
        )
        .check(
            "checkout",
            "Check out the new branch",
            d.create_branch_checkout,
        );
    form::open(spec, window, cx, move |v, window, cx| {
        let name = v.text("name");
        let checkout = v.check("checkout");
        remember(cx, |d| d.create_branch_checkout = checkout);
        let force = v.check("force");
        if force && head.as_deref() == Some(name.as_str()) && !checkout {
            // `git branch -f` refuses to move the checked-out branch.
            window.push_notification(
                Notification::error(format!("{name} is checked out — use Reset instead")),
                cx,
            );
            return;
        }
        run_one(
            &ctx,
            GitAction::CreateBranch {
                name: name.clone(),
                at: at.clone(),
                checkout,
                force,
            },
            After::SelectRef(name),
            window,
            cx,
        );
    });
}

pub fn rename_branch(ctx: &GitCtx, old: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let old = old.to_string();
    let ctx = ctx.clone();
    let existing = info.locals.iter().filter(|l| **l != old).cloned().collect();
    let spec = FormSpec::new(format!("Rename {old}"), "Rename").text(
        "name",
        "New name",
        old.clone(),
        "branch name",
        TextRule::RefName {
            existing,
            noun: "branch",
            force_key: None,
        },
    );
    form::open(spec, window, cx, move |v, window, cx| {
        let new = v.text("name");
        if new == old {
            return;
        }
        run_one(
            &ctx,
            GitAction::RenameBranch {
                old: old.clone(),
                new: new.clone(),
            },
            After::SelectRef(new),
            window,
            cx,
        );
    });
}

pub fn delete_branch(ctx: &GitCtx, name: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    if info.is_head(name) {
        window.push_notification(
            Notification::warning(format!(
                "{name} is checked out — check out another branch first"
            )),
            cx,
        );
        return;
    }
    let d = defaults(cx);
    let name = name.to_string();
    // Remotes that have a branch of the same name.
    let on_remotes: Vec<String> = info
        .remotes
        .iter()
        .filter(|r| info.remote_branches.contains(&format!("{r}/{name}")))
        .cloned()
        .collect();
    let mut spec = FormSpec::new(format!("Delete branch {name}?"), "Delete")
        .danger()
        .note(
            "merged",
            "Checking whether the branch is merged…",
            Tone::Muted,
        )
        .check_hint(
            "force",
            "Force delete",
            "Delete even if it has commits that are not merged into the current branch",
            d.delete_branch_force,
        );
    for (i, r) in on_remotes.iter().enumerate() {
        spec = spec.check(
            REMOTE_KEYS[i.min(REMOTE_KEYS.len() - 1)],
            format!("Also delete {r}/{name} on {r}"),
            false,
        );
    }
    let ctx2 = ctx.clone();
    let name2 = name.clone();
    let form = form::open(spec, window, cx, move |v, window, cx| {
        let mut actions = vec![GitAction::DeleteBranch {
            name: name2.clone(),
            force: v.check("force"),
        }];
        for (i, r) in on_remotes.iter().enumerate() {
            if v.check(REMOTE_KEYS[i.min(REMOTE_KEYS.len() - 1)]) {
                actions.push(GitAction::DeleteRemoteBranch {
                    remote: r.clone(),
                    name: name2.clone(),
                });
            }
        }
        run(&ctx2, actions, After::Nothing, window, cx);
    });
    // Merged into HEAD? (cheap, but off the UI thread)
    let repo = ctx.model.read(cx).repo.clone();
    let head = ctx.head_label(cx);
    cx.spawn(async move |cx| {
        let n2 = name.clone();
        let unmerged = cx
            .background_spawn(async move { repo.count_commits("HEAD", &n2).ok() })
            .await;
        form.update(cx, |f, cx| match unmerged {
            Some(0) => f.set_note("merged", format!("{name} is fully merged into {head}."), Tone::Muted, cx),
            Some(n) => {
                f.set_note(
                    "merged",
                    format!(
                        "{name} has {n} commit{} not merged into {head} — they will be lost unless another branch contains them. Check “Force delete” to delete anyway.",
                        if n == 1 { "" } else { "s" }
                    ),
                    Tone::Warning,
                    cx,
                );
            }
            None => f.set_note("merged", "", Tone::Muted, cx),
        });
    })
    .detach();
}

/// Keys for per-remote checkboxes.
const REMOTE_KEYS: [&str; 8] = ["r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7"];

pub fn push_branch(ctx: &GitCtx, branch: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    if info.remotes.is_empty() {
        window.push_notification(Notification::warning("This repository has no remotes."), cx);
        return;
    }
    let d = defaults(cx);
    let branch = branch.to_string();
    let default_remote = info.push_remote(&branch).unwrap_or_default();
    let remotes = info.remotes.clone();
    let selected = remotes
        .iter()
        .position(|r| *r == default_remote)
        .unwrap_or(0);
    let mut spec = FormSpec::new(format!("Push {branch}"), "Push");
    if remotes.len() > 1 {
        spec = spec.radio(
            "remote",
            "Remote",
            remotes
                .iter()
                .map(|r| SharedString::from(r.clone()))
                .collect(),
            selected,
        );
    } else {
        spec = spec.description(format!("Push {branch} to {}.", remotes[0]));
    }
    spec = spec
        .check_hint(
            "upstream",
            "Set upstream",
            "Track the remote branch so pull / push work without arguments",
            d.push_set_upstream,
        )
        .check_hint(
            "lease",
            "Force with lease",
            "Overwrite the remote branch if it has diverged, unless someone else pushed to it since your last fetch",
            d.push_force_with_lease,
        );
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let remote = remotes.get(v.choice("remote")).cloned().unwrap_or_default();
        let set_upstream = v.check("upstream");
        remember(cx, |d| d.push_set_upstream = set_upstream);
        run_one(
            &ctx,
            GitAction::Push {
                remote,
                branch: branch.clone(),
                options: PushOptions {
                    set_upstream,
                    force_with_lease: v.check("lease"),
                    force: false,
                },
            },
            After::Nothing,
            window,
            cx,
        );
    });
}

/// Push the current branch (opens the push dialog).
pub fn push_current(ctx: &GitCtx, window: &mut Window, cx: &mut App) {
    match ctx.head_branch(cx) {
        Some(b) => push_branch(ctx, &b, window, cx),
        None => window.push_notification(
            Notification::warning("HEAD is detached — check out a branch to push it."),
            cx,
        ),
    }
}

/// Pull the current branch from its upstream (no dialog). With the setting
/// “also pull submodules”, pulls the submodules too.
pub fn pull_current(ctx: &GitCtx, window: &mut Window, cx: &mut App) {
    if defaults(cx).pull_submodules {
        multi::pull_with_submodules(ctx, window, cx);
        return;
    }
    let info = ctx.info(cx);
    let Some(head) = info.head.clone() else {
        window.push_notification(
            Notification::warning("HEAD is detached — check out a branch to pull."),
            cx,
        );
        return;
    };
    let Some((remote, branch)) = info.upstream(&head) else {
        window.push_notification(
            Notification::warning(format!(
                "{head} has no upstream branch — push it with “Set upstream” first."
            )),
            cx,
        );
        return;
    };
    run_one(
        ctx,
        GitAction::Pull {
            remote,
            branch,
            no_fast_forward: false,
            squash: false,
        },
        After::SelectHead,
        window,
        cx,
    );
}

/// Fast-forward the (not checked out) local `branch` from its upstream.
pub fn fetch_into_local(ctx: &GitCtx, branch: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let Some((remote, remote_branch)) = info.upstream(branch) else {
        window.push_notification(
            Notification::warning(format!("{branch} has no upstream")),
            cx,
        );
        return;
    };
    run_one(
        ctx,
        GitAction::FetchIntoLocal {
            remote,
            remote_branch,
            local_branch: branch.into(),
            force: false,
        },
        After::SelectRef(branch.into()),
        window,
        cx,
    );
}

/// Update the local branch of the same name from remote branch `remote_ref` (dialog).
pub fn fetch_remote_into_local(ctx: &GitCtx, remote_ref: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let Some((remote, rb)) = info.split_remote(remote_ref) else {
        return;
    };
    let local = rb.clone();
    let ctx = ctx.clone();
    let spec = FormSpec::new(format!("Fetch {remote_ref} into {local}"), "Fetch")
        .description(format!(
            "Fetches {rb} from {remote} and updates the local branch {local}."
        ))
        .check_hint(
            "force",
            "Force",
            "Allow a non-fast-forward update (local commits on the branch are dropped)",
            false,
        );
    form::open(spec, window, cx, move |v, window, cx| {
        run_one(
            &ctx,
            GitAction::FetchIntoLocal {
                remote: remote.clone(),
                remote_branch: rb.clone(),
                local_branch: local.clone(),
                force: v.check("force"),
            },
            After::SelectRef(local.clone()),
            window,
            cx,
        );
    });
}

pub fn delete_remote_branch(ctx: &GitCtx, remote_ref: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let Some((remote, name)) = info.split_remote(remote_ref) else {
        return;
    };
    let ctx = ctx.clone();
    form::confirm(
        format!("Delete {remote_ref}?"),
        format!("Deletes the branch {name} on the remote {remote} for everyone."),
        "Delete",
        true,
        window,
        cx,
        move |window, cx| {
            run_one(
                &ctx,
                GitAction::DeleteRemoteBranch {
                    remote: remote.clone(),
                    name: name.clone(),
                },
                After::Nothing,
                window,
                cx,
            )
        },
    );
}

// ---------------------------------------------------------------------------
// Merge
// ---------------------------------------------------------------------------

/// What is being merged (for wording).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MergeKind {
    Branch,
    RemoteBranch,
    Tag,
    Commit,
}

/// Merge `target` (ref name or commit id) into the current branch.
pub fn merge(ctx: &GitCtx, target: &str, kind: MergeKind, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    if info.operation.is_some() {
        window.push_notification(
            Notification::warning("Finish or abort the operation in progress first."),
            cx,
        );
        return;
    }
    let d = defaults(cx);
    let into = ctx.head_label(cx);
    let label = match kind {
        MergeKind::Commit => format!("commit {}", short(target)),
        _ => target.to_string(),
    };
    let noun = match kind {
        MergeKind::Branch => "branch",
        MergeKind::RemoteBranch => "remote branch",
        MergeKind::Tag => "tag",
        MergeKind::Commit => "commit",
    };
    let into_desc = if info.head.is_some() {
        format!("{into} (the current branch)")
    } else {
        "the detached HEAD".to_string()
    };
    let spec = FormSpec::new(format!("Merge {label} into {into}"), "Merge")
        .description(format!("Merges the {noun} {label} into {into_desc}."))
        .note("summary", "Counting commits…", Tone::Muted)
        .check_hint(
            "no_ff",
            "Create a merge commit even if a fast-forward is possible",
            "--no-ff: keeps the merged history visible as its own lane",
            d.merge_no_ff,
        )
        .check_hint(
            "squash",
            "Squash commits",
            "--squash: combine all changes into a single new commit on the current branch",
            d.merge_squash,
        )
        .check_hint(
            "no_commit",
            "Don't commit",
            "--no-commit: stage the result so you can review it before committing",
            d.merge_no_commit,
        )
        .note(
            "dirty",
            if info.dirty {
                "You have uncommitted changes. Git refuses the merge if it would touch them."
            } else {
                ""
            },
            Tone::Warning,
        );
    let target_s = target.to_string();
    let ctx2 = ctx.clone();
    let form = form::open_with(
        spec,
        // Squash and --no-ff exclude each other.
        Some(std::rc::Rc::new(
            |f: &mut form::FormDialog, key, value, cx| {
                if value && key == "squash" && f.check_value("no_ff") {
                    f.set_check("no_ff", false, cx);
                } else if value && key == "no_ff" && f.check_value("squash") {
                    f.set_check("squash", false, cx);
                }
            },
        )),
        window,
        cx,
        move |v, window, cx| {
            let options = MergeOptions {
                no_fast_forward: v.check("no_ff"),
                squash: v.check("squash"),
                no_commit: v.check("no_commit"),
            };
            let o = options.clone();
            remember(cx, |d| {
                d.merge_no_ff = o.no_fast_forward;
                d.merge_squash = o.squash;
                d.merge_no_commit = o.no_commit;
            });
            run_one(
                &ctx2,
                GitAction::Merge {
                    target: target_s.clone(),
                    options,
                },
                After::SelectHead,
                window,
                cx,
            );
        },
    );
    // Summary: how many commits, fast-forward possible?
    let repo = ctx.model.read(cx).repo.clone();
    let target = target.to_string();
    cx.spawn(async move |cx| {
        let t = target.clone();
        let (count, ff) = cx
            .background_spawn(async move {
                (
                    repo.count_commits("HEAD", &t).ok(),
                    repo.is_ancestor("HEAD", &t).ok(),
                )
            })
            .await;
        form.update(cx, |f, cx| {
            let (text, tone) = match (count, ff) {
                (Some(0), _) => (
                    format!("{into} already contains {label} — nothing to merge."),
                    Tone::Warning,
                ),
                (Some(n), Some(true)) => (
                    format!(
                        "{n} commit{} to merge. A fast-forward is possible.",
                        if n == 1 { "" } else { "s" }
                    ),
                    Tone::Info,
                ),
                (Some(n), _) => (
                    format!("{n} commit{} to merge.", if n == 1 { "" } else { "s" }),
                    Tone::Info,
                ),
                (None, _) => (String::new(), Tone::Muted),
            };
            f.set_note("summary", text, tone, cx);
        });
    })
    .detach();
}

pub fn merge_abort(ctx: &GitCtx, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    form::confirm(
        "Abort the merge?",
        "Returns to the state before the merge. Conflict resolutions and staged merge results are discarded.",
        "Abort merge",
        true,
        window,
        cx,
        move |window, cx| run_one(&ctx, GitAction::MergeAbort, After::SelectHead, window, cx),
    );
}

pub fn merge_continue(ctx: &GitCtx, window: &mut Window, cx: &mut App) {
    let conflicted = ctx
        .snapshot(cx)
        .and_then(|s| s.status.as_ref().map(|st| st.conflicted))
        .unwrap_or(0);
    if conflicted > 0 {
        window.push_notification(
            Notification::warning(format!(
                "{conflicted} file{} still {} conflicts — resolve and stage {} first.",
                if conflicted == 1 { "" } else { "s" },
                if conflicted == 1 { "has" } else { "have" },
                if conflicted == 1 { "it" } else { "them" },
            )),
            cx,
        );
        return;
    }
    run_one(ctx, GitAction::MergeContinue, After::SelectHead, window, cx);
}

// ---------------------------------------------------------------------------
// Commit actions
// ---------------------------------------------------------------------------

pub fn cherry_pick(ctx: &GitCtx, id: &str, subject: &str, window: &mut Window, cx: &mut App) {
    let d = defaults(cx);
    let id = id.to_string();
    let ctx = ctx.clone();
    let into = ctx.head_label(cx);
    let spec = FormSpec::new(
        format!("Cherry-pick {} onto {into}", short(&id)),
        "Cherry-pick",
    )
    .description(format!("“{subject}”"))
    .check_hint(
        "x",
        "Record origin",
        "-x: append “(cherry picked from commit …)” to the message",
        d.cherry_pick_record_origin,
    )
    .check_hint(
        "no_commit",
        "Don't commit",
        "--no-commit: apply the changes to the working tree and index only",
        d.cherry_pick_no_commit,
    );
    form::open(spec, window, cx, move |v, window, cx| {
        let (x, nc) = (v.check("x"), v.check("no_commit"));
        remember(cx, |d| {
            d.cherry_pick_record_origin = x;
            d.cherry_pick_no_commit = nc;
        });
        run_one(
            &ctx,
            GitAction::CherryPick {
                id: id.clone(),
                record_origin: x,
                no_commit: nc,
            },
            After::SelectHead,
            window,
            cx,
        );
    });
}

pub fn revert(ctx: &GitCtx, id: &str, subject: &str, window: &mut Window, cx: &mut App) {
    let id = id.to_string();
    let ctx = ctx.clone();
    let into = ctx.head_label(cx);
    form::confirm(
        format!("Revert {}?", short(&id)),
        format!("Creates a new commit on {into} that undoes “{subject}”."),
        "Revert",
        false,
        window,
        cx,
        move |window, cx| {
            run_one(
                &ctx,
                GitAction::Revert { id: id.clone() },
                After::SelectHead,
                window,
                cx,
            )
        },
    );
}

pub fn reset(ctx: &GitCtx, target: &str, label: &str, window: &mut Window, cx: &mut App) {
    let d = defaults(cx);
    let into = ctx.head_label(cx);
    let target = target.to_string();
    let label = label.to_string();
    let modes = vec![
        SharedString::from("Soft — keep all changes, staged"),
        SharedString::from("Mixed — keep the working tree, unstage changes"),
        SharedString::from("Hard — discard all uncommitted changes"),
    ];
    let selected = match d.reset_mode {
        ResetModeSetting::Soft => 0,
        ResetModeSetting::Mixed => 1,
        ResetModeSetting::Hard => 2,
    };
    let spec = FormSpec::new(format!("Reset {into} to {label}"), "Reset")
        .description(format!(
            "Moves {into} to {label}. Commits after it are no longer on {into}."
        ))
        .radio("mode", "Mode", modes, selected);
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let mode = match v.choice("mode") {
            0 => ResetMode::Soft,
            2 => ResetMode::Hard,
            _ => ResetMode::Mixed,
        };
        let action = GitAction::Reset {
            target: target.clone(),
            mode,
        };
        if mode == ResetMode::Hard {
            let ctx = ctx.clone();
            form::confirm(
                "Discard all uncommitted changes?",
                format!(
                    "A hard reset of {into} overwrites the working tree. Uncommitted changes are lost and cannot be recovered."
                ),
                "Reset and discard",
                true,
                window,
                cx,
                move |window, cx| run_one(&ctx, action.clone(), After::SelectHead, window, cx),
            );
        } else {
            run_one(&ctx, action, After::SelectHead, window, cx);
        }
    });
}

// ---------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------

pub fn create_tag(ctx: &GitCtx, at: &str, at_label: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let d = defaults(cx);
    let at = at.to_string();
    let remote = info.push_remote(info.head.as_deref().unwrap_or(""));
    let mut spec = FormSpec::new("Create tag", "Create tag")
        .description(format!("New tag at {at_label}."))
        .text(
            "name",
            "Tag name",
            "",
            "e.g. v1.2.0",
            TextRule::RefName {
                existing: info.tags.clone(),
                noun: "tag",
                force_key: Some("force"),
            },
        )
        .check("force", "Replace the existing tag", false)
        .text(
            "message",
            "Message (makes an annotated tag; leave empty for a lightweight tag)",
            "",
            "Release notes…",
            TextRule::Any,
        );
    if let Some(r) = &remote {
        spec = spec.check("push", format!("Push the tag to {r}"), d.tag_push);
    }
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let name = v.text("name");
        let message = v.text("message");
        let push = v.check("push");
        remember(cx, |d| {
            d.tag_push = push;
            d.tag_annotated = !message.is_empty();
        });
        let mut actions = vec![GitAction::CreateTag {
            name: name.clone(),
            at: at.clone(),
            message: (!message.is_empty()).then_some(message),
            force: v.check("force"),
        }];
        if push && let Some(r) = &remote {
            actions.push(GitAction::PushTag {
                remote: r.clone(),
                name: name.clone(),
            });
        }
        run(&ctx, actions, After::SelectRef(name), window, cx);
    });
}

pub fn push_tag(ctx: &GitCtx, name: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    if info.remotes.is_empty() {
        window.push_notification(Notification::warning("This repository has no remotes."), cx);
        return;
    }
    let name = name.to_string();
    let remotes = info.remotes.clone();
    let default = info
        .push_remote(info.head.as_deref().unwrap_or(""))
        .unwrap_or_default();
    let mut spec = FormSpec::new(format!("Push tag {name}"), "Push");
    if remotes.len() > 1 {
        spec = spec.radio(
            "remote",
            "Remote",
            remotes
                .iter()
                .map(|r| SharedString::from(r.clone()))
                .collect(),
            remotes.iter().position(|r| *r == default).unwrap_or(0),
        );
    } else {
        spec = spec.description(format!("Push the tag {name} to {}.", remotes[0]));
    }
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let remote = remotes.get(v.choice("remote")).cloned().unwrap_or_default();
        run_one(
            &ctx,
            GitAction::PushTag {
                remote,
                name: name.clone(),
            },
            After::Nothing,
            window,
            cx,
        );
    });
}

pub fn delete_tag(ctx: &GitCtx, name: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let d = defaults(cx);
    let name = name.to_string();
    let remotes: Vec<String> = info
        .remotes
        .iter()
        .take(REMOTE_KEYS.len())
        .cloned()
        .collect();
    let mut spec = FormSpec::new(format!("Delete tag {name}?"), "Delete").danger();
    for (i, r) in remotes.iter().enumerate() {
        spec = spec.check(
            REMOTE_KEYS[i],
            format!("Also delete it on {r}"),
            d.delete_tag_on_remote,
        );
    }
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let mut actions = Vec::new();
        let mut any_remote = false;
        for (i, r) in remotes.iter().enumerate() {
            if v.check(REMOTE_KEYS[i]) {
                any_remote = true;
                actions.push(GitAction::DeleteRemoteTag {
                    remote: r.clone(),
                    name: name.clone(),
                });
            }
        }
        if !remotes.is_empty() {
            remember(cx, |d| d.delete_tag_on_remote = any_remote);
        }
        actions.push(GitAction::DeleteTag { name: name.clone() });
        run(&ctx, actions, After::Nothing, window, cx);
    });
}

// ---------------------------------------------------------------------------
// Stashes
// ---------------------------------------------------------------------------

pub fn stash_push(ctx: &GitCtx, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    if !info.dirty {
        window.push_notification(Notification::info("No uncommitted changes to stash."), cx);
        return;
    }
    let d = defaults(cx);
    let spec = FormSpec::new("Stash uncommitted changes", "Stash")
        .text(
            "message",
            "Message (optional)",
            "",
            "What are these changes?",
            TextRule::Any,
        )
        .check(
            "untracked",
            "Include untracked files",
            d.stash_include_untracked,
        );
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let untracked = v.check("untracked");
        remember(cx, |d| d.stash_include_untracked = untracked);
        let message = v.text("message");
        run_one(
            &ctx,
            GitAction::StashPush {
                message: (!message.is_empty()).then_some(message),
                include_untracked: untracked,
            },
            After::SelectHead,
            window,
            cx,
        );
    });
}

pub fn stash_apply(ctx: &GitCtx, index: usize, pop: bool, window: &mut Window, cx: &mut App) {
    let d = defaults(cx);
    let verb = if pop { "Pop" } else { "Apply" };
    let spec = FormSpec::new(format!("{verb} stash@{{{index}}}"), verb)
        .description(if pop {
            "Applies the stash to the working tree and removes it from the stash list."
        } else {
            "Applies the stash to the working tree and keeps it in the stash list."
        })
        .check_hint(
            "index",
            "Reinstate index",
            "--index: also restore which changes were staged",
            d.stash_reinstate_index,
        );
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let reinstate_index = v.check("index");
        remember(cx, |d| d.stash_reinstate_index = reinstate_index);
        let action = if pop {
            GitAction::StashPop {
                index,
                reinstate_index,
            }
        } else {
            GitAction::StashApply {
                index,
                reinstate_index,
            }
        };
        run_one(&ctx, action, After::Nothing, window, cx);
    });
}

pub fn stash_branch(ctx: &GitCtx, index: usize, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let spec = FormSpec::new(format!("Create branch from stash@{{{index}}}"), "Create branch")
        .description("Creates a branch at the commit the stash was made on, checks it out and pops the stash onto it.")
        .text(
            "name",
            "Branch name",
            "",
            "branch name",
            TextRule::RefName {
                existing: info.locals.clone(),
                noun: "branch",
                force_key: None,
            },
        );
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let branch = v.text("name");
        run_one(
            &ctx,
            GitAction::StashBranch {
                index,
                branch: branch.clone(),
            },
            After::SelectRef(branch),
            window,
            cx,
        );
    });
}

pub fn stash_drop(ctx: &GitCtx, index: usize, message: &str, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    form::confirm(
        format!("Drop stash@{{{index}}}?"),
        format!("“{message}” will be deleted permanently."),
        "Drop",
        true,
        window,
        cx,
        move |window, cx| {
            run_one(
                &ctx,
                GitAction::StashDrop { index },
                After::Nothing,
                window,
                cx,
            )
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn split_remote_prefers_known_remotes() {
        let info = RepoInfo {
            remotes: vec!["origin".into(), "my/fork".into()],
            ..Default::default()
        };
        assert_eq!(
            info.split_remote("origin/feature/x"),
            Some(("origin".into(), "feature/x".into()))
        );
        assert_eq!(
            info.split_remote("my/fork/dev"),
            Some(("my/fork".into(), "dev".into()))
        );
    }

    #[::core::prelude::v1::test]
    fn done_messages() {
        let m = GitAction::Merge {
            target: "feature/x".into(),
            options: MergeOptions::default(),
        };
        assert_eq!(done_message(&m, Some("dev")), "Merged feature/x into dev");
        assert_eq!(
            done_message(&GitAction::StashDrop { index: 1 }, None),
            "Dropped stash@{1}"
        );
    }
}
