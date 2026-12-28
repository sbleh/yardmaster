//! Git actions across several repositories: pull incl. submodules, and
//! checking out a branch in submodules / the other repositories of the list.
//!
//! The git work lives in [`ym_git::multi`]; this module adds the dialogs,
//! the progress toast ("Pulling libs/ui (2/3)…"), muting the watchers and
//! refreshing every affected repository, and the summary (a toast, or a
//! per-repository result dialog when something failed).

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{ActiveTheme as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::*;
use ym_git::multi::{
    CheckoutGoal, CheckoutOptions, CheckoutRoot, DefaultOverrides, DeleteOptions, MultiProgress,
    PlannedAction, PlannedStep, StepResult, StepStatus,
};
use ym_git::{GitAction, Repo};

use super::form::{self, FormDialog, FormSpec, TextRule, Tone};
use super::{
    ActionToast, After, GitCtx, defaults, error_dialog, output_block, progress_toast, remember,
};
use crate::repo_model::{ActionFailure, RepoModel};
use crate::settings::Settings;

// ---------------------------------------------------------------------------
// Shared plumbing
// ---------------------------------------------------------------------------

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Open models whose root is (inside) one of `prefixes`: the repositories an
/// operation touches, their submodules opened as their own views, and
/// top-level repositories that are one of those submodules.
fn affected_models(ctx: &GitCtx, prefixes: &[PathBuf], cx: &App) -> Vec<Entity<RepoModel>> {
    let prefixes: Vec<PathBuf> = prefixes.iter().map(|p| canonical(p)).collect();
    let mut models = vec![ctx.model.clone()];
    for m in crate::workspace::open_models(cx) {
        if models.iter().any(|x| x.entity_id() == m.entity_id()) {
            continue;
        }
        let root = canonical(&m.read(cx).root());
        if prefixes.iter().any(|p| root.starts_with(p)) {
            models.push(m);
        }
    }
    models
}

/// Mark `models` busy (watchers muted) for the duration of a batch.
fn begin(
    models: &[Entity<RepoModel>],
    title: &str,
    cx: &mut App,
) -> Vec<ym_git::watcher::MuteGuard> {
    models
        .iter()
        .filter_map(|m| m.update(cx, |m, cx| m.begin_external_action(title.to_string(), cx)))
        .collect()
}

fn end(models: &[Entity<RepoModel>], cx: &mut App) {
    for m in models {
        m.update(cx, |m, cx| m.end_external_action(cx));
    }
}

fn any_running(models: &[Entity<RepoModel>], window: &mut Window, cx: &mut App) -> bool {
    let busy = models.iter().any(|m| m.read(cx).is_running_action());
    if busy {
        window.push_notification(
            Notification::warning(
                "Another git action is still running in one of the repositories.",
            ),
            cx,
        );
    }
    busy
}

/// "Pulling libs/ui (2/3)" for the progress toast.
fn progress_title(verb: &str, p: &MultiProgress) -> String {
    format!("{verb} {} ({}/{})", p.label, p.index, p.total)
}

// ---------------------------------------------------------------------------
// Summaries
// ---------------------------------------------------------------------------

/// What a multi-repo operation was, for wording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MultiKind {
    Pull,
    /// Every repository of the list, each with its submodules.
    PullAll,
    Checkout {
        name: String,
    },
    /// Every repository to its own default branch.
    Defaults,
    /// Delete a branch (local / remote, with submodules).
    Delete {
        name: String,
    },
}

/// Short category of a skip reason, for grouping in toasts.
fn skip_category(reason: &str) -> String {
    if reason.ends_with("has no upstream") {
        "no upstream".into()
    } else if reason.starts_with("no branch ") {
        "branch not found".into()
    } else if reason.starts_with("only ") && reason.ends_with(" exists") {
        "remote branch only".into()
    } else {
        reason.to_string()
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// "(1 skipped: detached)", "(2 already on it, 1 skipped: branch not found)".
fn tail_notes(unchanged: usize, skips: &[&str], kind: &MultiKind) -> String {
    let mut notes = Vec::new();
    if unchanged > 0 {
        notes.push(match kind {
            MultiKind::Pull => format!("{unchanged} already up to date"),
            _ => format!("{unchanged} already on it"),
        });
    }
    if !skips.is_empty() {
        let mut cats: Vec<String> = skips.iter().map(|r| skip_category(r)).collect();
        cats.sort();
        cats.dedup();
        if cats.len() == 1 {
            notes.push(format!("{} skipped: {}", skips.len(), cats[0]));
        } else {
            notes.push(format!("{} skipped", skips.len()));
        }
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!(" ({})", notes.join(", "))
    }
}

/// One-line summary for the success toast. `results[0]` is the main
/// repository.
pub fn summary(kind: &MultiKind, results: &[StepResult]) -> String {
    let Some((main, rest)) = results.split_first() else {
        return String::new();
    };
    let done: Vec<&StepResult> = rest
        .iter()
        .filter(|r| matches!(r.status, StepStatus::Done(_)))
        .collect();
    let unchanged = rest
        .iter()
        .filter(|r| matches!(r.status, StepStatus::Unchanged(_)))
        .count();
    let mut skips: Vec<&str> = rest
        .iter()
        .filter_map(|r| match &r.status {
            StepStatus::Skipped(s) => Some(s.as_str()),
            _ => None,
        })
        .collect();
    let main_done = matches!(main.status, StepStatus::Done(_));
    if let StepStatus::Skipped(s) = &main.status {
        skips.insert(0, s.as_str());
    }
    match kind {
        MultiKind::Pull => {
            let current =
                |r: &StepResult| r.status == StepStatus::Done("already up to date".into());
            let pulled_main = main_done && !current(main);
            let n = done.iter().filter(|r| !current(r)).count();
            let up_to_date = usize::from(main_done && current(main))
                + done.iter().filter(|r| current(r)).count();
            let head = match (pulled_main, n) {
                (true, 0) => format!("Pulled {}", main.label),
                (true, n) => format!(
                    "Pulled {} + {}",
                    main.label,
                    plural(n, "submodule", "submodules")
                ),
                (false, 0) if up_to_date > 0 => {
                    return format!(
                        "Everything already up to date{}",
                        tail_notes(0, &skips, kind)
                    );
                }
                (false, 0) => "Nothing to pull".to_string(),
                (false, n) => format!("Pulled {}", plural(n, "submodule", "submodules")),
            };
            format!("{head}{}", tail_notes(up_to_date, &skips, kind))
        }
        MultiKind::PullAll => {
            // Every repository's own row has depth 0, its submodules below.
            let current =
                |r: &StepResult| r.status == StepStatus::Done("already up to date".into());
            let pulled = |r: &&StepResult| matches!(r.status, StepStatus::Done(_)) && !current(r);
            let repos = results
                .iter()
                .filter(|r| r.depth == 0)
                .filter(pulled)
                .count();
            let subs = results
                .iter()
                .filter(|r| r.depth > 0)
                .filter(pulled)
                .count();
            let up_to_date = results.iter().filter(|r| current(r)).count();
            let skipped = results
                .iter()
                .filter(|r| matches!(r.status, StepStatus::Skipped(_)))
                .count();
            let head = match (repos, subs) {
                (0, 0) if up_to_date > 0 => "Everything already up to date".to_string(),
                (0, 0) => "Nothing to pull".to_string(),
                (r, 0) => format!("Pulled {}", plural(r, "repository", "repositories")),
                (0, s) => format!("Pulled {}", plural(s, "submodule", "submodules")),
                (r, s) => format!(
                    "Pulled {} + {}",
                    plural(r, "repository", "repositories"),
                    plural(s, "submodule", "submodules")
                ),
            };
            let mut notes = Vec::new();
            if (repos > 0 || subs > 0) && up_to_date > 0 {
                notes.push(format!("{up_to_date} up to date"));
            }
            if skipped > 0 {
                notes.push(format!("{skipped} skipped"));
            }
            if notes.is_empty() {
                head
            } else {
                format!("{head} ({})", notes.join(", "))
            }
        }
        MultiKind::Delete { name } => {
            let done = |prefix: &str| {
                results
                    .iter()
                    .filter(|r| matches!(&r.status, StepStatus::Done(d) if d.starts_with(prefix)))
                    .count()
            };
            let (l, r) = (
                done("deleted local"),
                done("deleted ") - done("deleted local"),
            );
            let repos = {
                let mut labels: Vec<&str> = results
                    .iter()
                    .filter(|x| matches!(x.status, StepStatus::Done(_)))
                    .map(|x| x.label.as_str())
                    .collect();
                labels.dedup();
                labels.len()
            };
            let skipped = results
                .iter()
                .filter(|r| matches!(r.status, StepStatus::Skipped(_)))
                .count();
            let what = match (l, r) {
                (0, 0) => return format!("Nothing deleted: no {name} found"),
                (l, 0) => plural(l, "local branch", "local branches"),
                (0, r) => plural(r, "remote branch", "remote branches"),
                (l, r) => format!(
                    "{} + {}",
                    plural(l, "local branch", "local branches"),
                    plural(r, "remote branch", "remote branches")
                ),
            };
            let mut text = format!("Deleted {name}: {what}");
            if repos > 1 {
                text.push_str(&format!(" in {} repositories", repos));
            }
            if skipped > 0 {
                text.push_str(&format!(" ({skipped} skipped: checked out)"));
            }
            text
        }
        MultiKind::Checkout { name } => {
            let n = done.len();
            let head = if n == 0 {
                format!("Checked out {name} in {}", main.label)
            } else {
                format!("Checked out {name} in {} + {} more", main.label, n)
            };
            format!("{head}{}", tail_notes(unchanged, &skips, kind))
        }
        MultiKind::Defaults => {
            // Here `results[0]` is a planned step like the others.
            let n = done.len() + usize::from(main_done);
            let u = unchanged + usize::from(matches!(main.status, StepStatus::Unchanged(_)));
            let head = if n == 0 {
                "Every repository is already on its default branch".to_string()
            } else {
                format!(
                    "Checked out the default branch in {}",
                    plural(n, "repository", "repositories")
                )
            };
            if n == 0 && skips.is_empty() {
                return head;
            }
            format!("{head}{}", tail_notes(u, &skips, kind))
        }
    }
}

/// Toast when nothing failed, else the per-repository result dialog.
fn report(
    kind: MultiKind,
    results: Vec<StepResult>,
    window: &mut Window,
    cx: &mut App,
    key: usize,
) {
    window.remove_notification1::<ActionToast>(key, cx);
    if results.iter().any(StepResult::is_failure) {
        result_dialog(kind, results, window, cx);
    } else {
        window.push_notification(
            Notification::success(summary(&kind, &results)).id1::<ActionToast>(key),
            cx,
        );
    }
}

fn result_dialog(kind: MultiKind, results: Vec<StepResult>, window: &mut Window, cx: &mut App) {
    let failed = results.iter().filter(|r| r.is_failure()).count();
    let title: SharedString = match &kind {
        MultiKind::Pull => format!("Pull incl. submodules — {} failed", failed),
        MultiKind::PullAll => format!("Pull all repositories — {} failed", failed),
        MultiKind::Checkout { name } => format!("Checkout {name} — {} failed", failed),
        MultiKind::Defaults => format!("Check out default branches — {} failed", failed),
        MultiKind::Delete { name } => format!("Delete {name} — {} failed", failed),
    }
    .into();
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme().clone();
        let mut list = v_flex().gap_1p5();
        for (ix, r) in results.iter().enumerate() {
            let (glyph, color, detail) = match &r.status {
                StepStatus::Done(d) => ("✓", theme.success, d.clone()),
                StepStatus::Unchanged(d) => ("✓", theme.muted_foreground, d.clone()),
                StepStatus::Skipped(d) => ("–", theme.muted_foreground, format!("skipped: {d}")),
                StepStatus::Failed(_) => ("✗", theme.danger, "failed".to_string()),
            };
            let row = h_flex()
                .gap_2()
                .items_center()
                .pl(px(r.depth as f32 * 12.))
                .child(
                    div()
                        .w(px(14.))
                        .text_color(color)
                        .font_weight(FontWeight::BOLD)
                        .child(glyph),
                )
                .child(
                    div()
                        .font_family(theme.mono_font_family.clone())
                        .child(r.label.clone()),
                )
                .child(div().text_color(theme.muted_foreground).child(detail));
            list = list.child(row);
            if let StepStatus::Failed(msg) = &r.status {
                list = list.child(div().pl(px(r.depth as f32 * 12. + 22.)).child(output_block(
                    format!("multi-output-{ix}"),
                    msg,
                    cx,
                )));
            }
        }
        dialog.title(title.clone()).w(px(680.)).child(
            v_flex()
                .gap_3()
                .text_sm()
                .child(
                    div()
                        .id("multi-results")
                        .max_h(px(520.))
                        .overflow_y_scroll()
                        .child(list),
                )
                .child(
                    h_flex().justify_end().child(
                        Button::new("multi-close")
                            .label("Close")
                            .primary()
                            .on_click(|_, w, cx| w.close_dialog(cx)),
                    ),
                ),
        )
    });
}

// ---------------------------------------------------------------------------
// Pull incl. submodules
// ---------------------------------------------------------------------------

/// Pull the current branch of `ctx`'s repository and of every submodule
/// (recursively) that is on a branch with an upstream.
pub fn pull_with_submodules(ctx: &GitCtx, window: &mut Window, cx: &mut App) {
    // Deferred: callers may be inside a workspace update, and this reads
    // the workspace's repository list.
    let ctx = ctx.clone();
    window.defer(cx, move |window, cx| {
        pull_with_submodules_now(&ctx, window, cx)
    });
}

fn pull_with_submodules_now(ctx: &GitCtx, window: &mut Window, cx: &mut App) {
    let (root, label) = {
        let m = ctx.model.read(cx);
        (m.root(), m.name.to_string())
    };
    let models = affected_models(ctx, std::slice::from_ref(&root), cx);
    if any_running(&models, window, cx) {
        return;
    }
    let key = ctx.model.entity_id().as_u64() as usize;
    let guards = begin(&models, "Pulling incl. submodules", cx);
    window.remove_notification1::<ActionToast>(key, cx);
    window.push_notification(progress_toast(format!("Pulling {label}"), true, key), cx);
    let view = ctx.view.clone();
    window
        .spawn(cx, async move |cx| {
            let (tx, rx) = async_channel::unbounded::<MultiProgress>();
            let task = cx.background_spawn({
                let label = label.clone();
                async move {
                    ym_git::multi::pull_with_submodules(&root, &label, &mut |p| {
                        let _ = tx.try_send(p);
                    })
                }
            });
            while let Ok(p) = rx.recv().await {
                cx.update(|window, cx| {
                    window.remove_notification1::<ActionToast>(key, cx);
                    window.push_notification(
                        progress_toast(progress_title("Pulling", &p), true, key),
                        cx,
                    );
                })
                .ok();
            }
            let results = task.await;
            drop(guards);
            cx.update(|window, cx| {
                end(&models, cx);
                report(MultiKind::Pull, results, window, cx, key);
                if let Some(v) = view.and_then(|v| v.upgrade()) {
                    v.update(cx, |v, cx| v.select_after_refresh(After::SelectHead, cx));
                }
            })
            .ok();
        })
        .detach();
}

/// Pull every repository of the list, each with its submodules (as
/// "pull incl. submodules" does for one), one after the other.
pub fn pull_all(window: &mut Window, cx: &mut App) {
    window.defer(cx, pull_all_now);
}

fn pull_all_now(window: &mut Window, cx: &mut App) {
    let roots = crate::workspace::repo_list(cx);
    if roots.is_empty() {
        return;
    }
    let models = crate::workspace::open_models(cx);
    if any_running(&models, window, cx) {
        return;
    }
    // One toast for the whole batch, independent of any repository.
    let key = usize::MAX - 1;
    let guards = begin(&models, "Pulling all repositories", cx);
    window.remove_notification1::<ActionToast>(key, cx);
    window.push_notification(
        progress_toast("Pulling all repositories".to_string(), true, key),
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            let (tx, rx) = async_channel::unbounded::<MultiProgress>();
            let task = cx.background_spawn(async move {
                let mut results = Vec::new();
                for (root, label) in &roots {
                    results.extend(ym_git::multi::pull_with_submodules(root, label, &mut |p| {
                        let _ = tx.try_send(p);
                    }));
                }
                results
            });
            while let Ok(p) = rx.recv().await {
                cx.update(|window, cx| {
                    window.remove_notification1::<ActionToast>(key, cx);
                    window.push_notification(
                        progress_toast(progress_title("Pulling", &p), true, key),
                        cx,
                    );
                })
                .ok();
            }
            let results = task.await;
            drop(guards);
            cx.update(|window, cx| {
                end(&models, cx);
                report(MultiKind::PullAll, results, window, cx, key);
            })
            .ok();
        })
        .detach();
}

// ---------------------------------------------------------------------------
// Merge one long-lived branch into the next (dev → staging → …)
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct PromoteTarget {
    /// Branch merged (`dev`).
    pub source: String,
    /// What is merged: `origin/dev` when it exists, else `dev`.
    pub source_ref: String,
    /// Branch merged into (`staging`).
    pub target: String,
    pub target_has_local: bool,
    pub target_has_remote: bool,
    pub remote: String,
    /// Branch checked out now (to return to afterwards).
    pub head: Option<String>,
    /// Local commits of the source that are not pushed (not included).
    pub source_unpushed: u32,
}

/// Confirm, then: check out the target (tracking branch if it only exists
/// on the remote), fast-forward it, merge the source, push, and check out
/// the previous branch again. Stops at the first failure (conflicts open the
/// conflict dialog).
pub fn promote_dialog(ctx: &GitCtx, t: PromoteTarget, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    window.defer(cx, move |window, cx| {
        promote_dialog_now(&ctx, t, window, cx)
    });
}

fn promote_dialog_now(ctx: &GitCtx, t: PromoteTarget, window: &mut Window, cx: &mut App) {
    let (src, dst, remote) = (t.source.clone(), t.target.clone(), t.remote.clone());
    let mut steps = Vec::new();
    if t.head.as_deref() != Some(dst.as_str()) {
        steps.push(format!("check out {dst}"));
    }
    if t.target_has_local && t.target_has_remote {
        steps.push(format!("update it from {remote}/{dst}"));
    }
    steps.push(format!("merge {}", t.source_ref));
    let mut spec = FormSpec::new(
        format!("Merge {src} into {dst}"),
        format!("Merge into {dst}"),
    )
    .width(560.)
    .description(format!("Will {}.", steps.join(", ")));
    if t.source_unpushed > 0 {
        spec = spec.note(
            "unpushed",
            format!(
                "Your local {src} has {} that {} not included: push {src} first to include {}.",
                plural(
                    t.source_unpushed as usize,
                    "unpushed commit",
                    "unpushed commits"
                ),
                if t.source_unpushed == 1 { "is" } else { "are" },
                if t.source_unpushed == 1 { "it" } else { "them" },
            ),
            Tone::Warning,
        );
    }
    spec = spec
        .check_alt(
            "push",
            format!("Push {dst} to {remote} afterwards"),
            'p',
            t.target_has_remote,
        )
        .check_alt(
            "noff",
            "Always create a merge commit (--no-ff)",
            'n',
            defaults(cx).merge_no_ff,
        );
    if let Some(h) = t.head.clone().filter(|h| *h != dst) {
        spec = spec.check_alt("back", format!("Check out {h} again afterwards"), 'b', true);
    }
    let ctx = ctx.clone();
    form::open(spec, window, cx, move |v, window, cx| {
        let mut actions = Vec::new();
        if t.head.as_deref() != Some(t.target.as_str()) {
            actions.push(if t.target_has_local {
                GitAction::CheckoutBranch {
                    name: t.target.clone(),
                }
            } else {
                GitAction::CheckoutRemoteBranch {
                    remote_branch: format!("{}/{}", t.remote, t.target),
                    local: t.target.clone(),
                }
            });
        }
        if t.target_has_local && t.target_has_remote {
            actions.push(GitAction::Pull {
                remote: t.remote.clone(),
                branch: t.target.clone(),
                no_fast_forward: false,
                squash: false,
            });
        }
        actions.push(GitAction::Merge {
            target: t.source_ref.clone(),
            options: ym_git::MergeOptions {
                no_fast_forward: v.check("noff"),
                ..Default::default()
            },
        });
        if v.check("push") {
            actions.push(GitAction::Push {
                remote: t.remote.clone(),
                branch: t.target.clone(),
                options: Default::default(),
            });
        }
        if v.check("back")
            && let Some(h) = &t.head
        {
            actions.push(GitAction::CheckoutBranch { name: h.clone() });
        }
        super::run(&ctx, actions, After::Nothing, window, cx);
    });
}

// ---------------------------------------------------------------------------
// Delete a branch (local / remote, with submodules)
// ---------------------------------------------------------------------------

/// What the delete dialog knows about the branch up front.
#[derive(Clone, Debug)]
pub struct DeleteTarget {
    pub name: String,
    pub has_local: bool,
    pub has_remote: bool,
    pub is_head: bool,
    /// Commits not in the base (`None`: unknown).
    pub ahead: Option<u32>,
    /// The base branch compared with (`dev`).
    pub base: String,
    /// Merged (PR merged or nothing beyond the base): deleting loses nothing.
    pub merged: bool,
    /// Default remote (`origin`).
    pub remote: String,
}

/// Dialog: delete the local and / or remote branch, optionally in every
/// submodule that has a branch with the same name.
pub fn delete_branch_dialog(ctx: &GitCtx, t: DeleteTarget, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    window.defer(cx, move |window, cx| {
        delete_branch_dialog_now(&ctx, t, window, cx)
    });
}

fn delete_branch_dialog_now(ctx: &GitCtx, t: DeleteTarget, window: &mut Window, cx: &mut App) {
    let (root, label) = {
        let m = ctx.model.read(cx);
        (m.root(), m.name.to_string())
    };
    let name = t.name.clone();
    let remote = t.remote.clone();
    let lost = match t.ahead {
        Some(n) if n > 0 && !t.merged => format!(
            " {} not in {} would be lost.",
            plural(n as usize, "commit", "commits"),
            t.base
        ),
        _ => String::new(),
    };
    let mut spec = FormSpec::new(format!("Delete {name}"), "Delete")
        .width(600.)
        .danger()
        .description(if t.merged {
            format!("{name} is merged into {}: nothing is lost.", t.base)
        } else {
            format!("{name} is not merged into {}.{lost}", t.base)
        });
    if t.has_local {
        if t.is_head {
            spec = spec.note(
                "head",
                format!("The local {name} is checked out here: check out another branch first to delete it."),
                Tone::Warning,
            );
        } else {
            spec = spec.check_alt(
                "local",
                format!("Delete the local branch {name}"),
                'l',
                true,
            );
        }
    }
    if t.has_remote {
        spec = spec.check_alt(
            "remote",
            format!("Delete {remote}/{name} on the remote (for everyone)"),
            'r',
            t.merged || !t.has_local,
        );
    }
    spec = spec
        .check_alt(
            "force",
            "Force: also delete local branches that are not merged (git branch -D)",
            'f',
            t.merged,
        )
        .check_alt(
            "subs",
            format!("The same in submodules that have a branch {name}"),
            's',
            true,
        )
        .note(
            "preview",
            "Checking which repositories have it…",
            Tone::Muted,
        );

    let ctx2 = ctx.clone();
    let (root2, label2, name2) = (root.clone(), label.clone(), name.clone());
    let form = form::open(spec, window, cx, move |v, window, cx| {
        let opts = DeleteOptions {
            local: v.check("local"),
            remote: v.check("remote"),
            force: v.check("force"),
            submodules: v.check("subs"),
        };
        if !opts.local && !opts.remote {
            return;
        }
        run_delete(
            &ctx2,
            root2.clone(),
            label2.clone(),
            name2.clone(),
            opts,
            window,
            cx,
        );
    });
    // Where the branch exists (root + submodules).
    form.update(cx, |_, cx| {
        cx.spawn(async move |this, cx| {
            let n = name.clone();
            let found = cx
                .background_spawn(async move { ym_git::multi::branch_presence(&root, &label, &n) })
                .await;
            this.update(cx, |f, cx| {
                let parts: Vec<String> = found
                    .iter()
                    .map(|(lab, l, r)| {
                        let what = match (l, r) {
                            (true, true) => format!("local + {remote}"),
                            (true, false) => "local".to_string(),
                            (false, true) => format!("{remote} only"),
                            (false, false) => String::new(),
                        };
                        format!("{lab}: {what}")
                    })
                    .collect();
                let text = if parts.is_empty() {
                    format!("No branch {name} found.")
                } else {
                    format!("Found {name} in {}", parts.join(" · "))
                };
                f.set_note("preview", text, Tone::Info, cx);
            })
            .ok();
        })
        .detach();
    });
}

fn run_delete(
    ctx: &GitCtx,
    root: PathBuf,
    label: String,
    name: String,
    opts: DeleteOptions,
    window: &mut Window,
    cx: &mut App,
) {
    let models = affected_models(ctx, std::slice::from_ref(&root), cx);
    if any_running(&models, window, cx) {
        return;
    }
    let key = ctx.model.entity_id().as_u64() as usize;
    let title = format!("Deleting {name}");
    let guards = begin(&models, &title, cx);
    window.remove_notification1::<ActionToast>(key, cx);
    window.push_notification(progress_toast(title, opts.remote, key), cx);
    window
        .spawn(cx, async move |cx| {
            let (tx, rx) = async_channel::unbounded::<MultiProgress>();
            let task = cx.background_spawn({
                let name = name.clone();
                async move {
                    let steps = ym_git::multi::plan_delete(&root, &label, &name, &opts);
                    ym_git::multi::run_steps(&steps, &mut |p| {
                        let _ = tx.try_send(p);
                    })
                }
            });
            while let Ok(p) = rx.recv().await {
                cx.update(|window, cx| {
                    window.remove_notification1::<ActionToast>(key, cx);
                    window.push_notification(
                        progress_toast(progress_title("Deleting in", &p), opts.remote, key),
                        cx,
                    );
                })
                .ok();
            }
            let results = task.await;
            drop(guards);
            cx.update(|window, cx| {
                end(&models, cx);
                report(MultiKind::Delete { name }, results, window, cx, key);
            })
            .ok();
        })
        .detach();
}

// ---------------------------------------------------------------------------
// Checkout across submodules / repositories
// ---------------------------------------------------------------------------

/// Which extra repositories a checkout also covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extras {
    pub submodules: bool,
    pub other_repos: bool,
    pub create_tracking: bool,
    pub fallback_to_default: bool,
}

impl Extras {
    fn any(&self) -> bool {
        self.submodules || self.other_repos
    }
}

/// The user's default-branch overrides, keyed by canonical path.
pub fn default_overrides(cx: &App) -> DefaultOverrides {
    Settings::get(cx).default_branch_overrides()
}

/// The user's default-branch override for `path`, if any.
pub fn default_override(path: &Path, cx: &App) -> Option<String> {
    default_overrides(cx).remove(&canonical(path))
}

/// Roots to plan in: the main repository (planned itself only with
/// `include_main`) and, with `other_repos`, every other repository of the
/// list.
fn checkout_roots(
    ctx: &GitCtx,
    other_repos: bool,
    include_main: bool,
    cx: &App,
) -> Vec<CheckoutRoot> {
    let (root, label) = {
        let m = ctx.model.read(cx);
        (m.root(), m.name.to_string())
    };
    let main_c = canonical(&root);
    let mut roots = vec![CheckoutRoot {
        path: root,
        label,
        include_self: include_main,
    }];
    if other_repos {
        for (path, name) in crate::workspace::repo_list(cx) {
            if canonical(&path) != main_c {
                roots.push(CheckoutRoot {
                    path,
                    label: name,
                    include_self: true,
                });
            }
        }
    }
    roots
}

/// Check out `name` in `ctx`'s repository with `main_action` (None: it is
/// already on `name`), then in the extra repositories. A failure of the
/// main checkout stops everything.
pub fn run_checkout(
    ctx: &GitCtx,
    main_actions: Vec<GitAction>,
    name: String,
    extras: Extras,
    window: &mut Window,
    cx: &mut App,
) {
    let ctx = ctx.clone();
    window.defer(cx, move |window, cx| {
        run_checkout_now(&ctx, main_actions, name, extras, window, cx)
    });
}

fn run_checkout_now(
    ctx: &GitCtx,
    main_actions: Vec<GitAction>,
    name: String,
    extras: Extras,
    window: &mut Window,
    cx: &mut App,
) {
    if !extras.any() {
        super::run(ctx, main_actions, After::SelectHead, window, cx);
        return;
    }
    let roots = checkout_roots(ctx, extras.other_repos, false, cx);
    let opts = CheckoutOptions {
        submodules: extras.submodules,
        create_tracking: extras.create_tracking,
        fallback_to_default: extras.fallback_to_default,
        overrides: default_overrides(cx),
    };
    run_planned(
        ctx,
        roots,
        CheckoutGoal::Branch(name.clone()),
        opts,
        main_actions,
        MultiKind::Checkout { name },
        window,
        cx,
    );
}

/// The shared batch: (optionally) the main checkout, then plan `goal` in
/// `roots` and run every step, with progress, muted watchers, refreshes and
/// a summary.
#[allow(clippy::too_many_arguments)]
fn run_planned(
    ctx: &GitCtx,
    roots: Vec<CheckoutRoot>,
    goal: CheckoutGoal,
    opts: CheckoutOptions,
    main_actions: Vec<GitAction>,
    kind: MultiKind,
    window: &mut Window,
    cx: &mut App,
) {
    let prefixes: Vec<PathBuf> = roots.iter().map(|r| r.path.clone()).collect();
    let models = affected_models(ctx, &prefixes, cx);
    if any_running(&models, window, cx) {
        return;
    }
    let key = ctx.model.entity_id().as_u64() as usize;
    let (main_root, main_label) = (roots[0].path.clone(), roots[0].label.clone());
    let head = ctx.head_branch(cx);
    let (title, verb) = match &kind {
        MultiKind::Checkout { name } => (
            format!("Checking out {name} in {main_label}"),
            format!("Checking out {name} in"),
        ),
        _ => (
            "Checking out default branches".to_string(),
            "Checking out the default branch of".to_string(),
        ),
    };
    let guards = begin(&models, &title, cx);
    window.remove_notification1::<ActionToast>(key, cx);
    window.push_notification(progress_toast(title, false, key), cx);
    let view = ctx.view.clone();
    window
        .spawn(cx, async move |cx| {
            let (tx, rx) = async_channel::unbounded::<MultiProgress>();
            let task = cx.background_spawn({
                let main_actions = main_actions.clone();
                let goal = goal.clone();
                async move {
                    let mut results = Vec::new();
                    // The main repository first; its failure stops everything.
                    if let CheckoutGoal::Branch(name) = &goal {
                        let status = if main_actions.is_empty() {
                            StepStatus::Unchanged(format!("already on {name}"))
                        } else {
                            let repo = Repo::open(&main_root).map_err(|e| {
                                (
                                    main_actions[0].clone(),
                                    ActionFailure {
                                        conflict: false,
                                        message: e.to_string(),
                                    },
                                )
                            })?;
                            for a in &main_actions {
                                if let Err(e) = repo.run(a) {
                                    return Err((
                                        a.clone(),
                                        ActionFailure {
                                            conflict: false,
                                            message: e.to_string(),
                                        },
                                    ));
                                }
                            }
                            let checked_out = main_actions.iter().any(|a| {
                                matches!(
                                    a,
                                    GitAction::CheckoutBranch { .. }
                                        | GitAction::CheckoutRemoteBranch { .. }
                                )
                            });
                            let pulled = main_actions
                                .iter()
                                .any(|a| matches!(a, GitAction::Pull { .. }));
                            StepStatus::Done(match (checked_out, pulled) {
                                (true, true) => format!("checked out and pulled {name}"),
                                (false, true) => format!("pulled {name}"),
                                _ => format!("checked out {name}"),
                            })
                        };
                        results.push(StepResult {
                            path: main_root.clone(),
                            label: main_label.clone(),
                            depth: 0,
                            status,
                        });
                    }
                    let steps = ym_git::multi::plan_checkout(&roots, &goal, &opts);
                    results.extend(ym_git::multi::run_steps(&steps, &mut |p| {
                        let _ = tx.try_send(p);
                    }));
                    Ok(results)
                }
            });
            while let Ok(p) = rx.recv().await {
                cx.update(|window, cx| {
                    window.remove_notification1::<ActionToast>(key, cx);
                    window.push_notification(
                        progress_toast(progress_title(&verb, &p), false, key),
                        cx,
                    );
                })
                .ok();
            }
            let outcome = task.await;
            drop(guards);
            cx.update(|window, cx| {
                end(&models, cx);
                match outcome {
                    Ok(results) => {
                        report(kind, results, window, cx, key);
                        if let Some(v) = view.and_then(|v| v.upgrade()) {
                            v.update(cx, |v, cx| v.select_after_refresh(After::SelectHead, cx));
                        }
                    }
                    Err((action, failure)) => {
                        window.remove_notification1::<ActionToast>(key, cx);
                        error_dialog(&action, head.as_deref(), &failure, window, cx);
                    }
                }
            })
            .ok();
        })
        .detach();
}

/// "label → master (default)", "label → skip (no dev)", …
fn step_line(s: &PlannedStep) -> String {
    let dflt = if s.via_default { " (default)" } else { "" };
    let what = match &s.action {
        PlannedAction::Checkout { name } => format!("{name}{dflt}"),
        PlannedAction::CreateTracking { local, .. } => {
            format!("{local}{dflt}, new tracking branch")
        }
        PlannedAction::Nothing { reason } => format!("{reason}{dflt}"),
        PlannedAction::Skip { reason } => match reason.strip_prefix("no branch ") {
            Some(b) => format!("skip (no {b})"),
            None => format!("skip ({reason})"),
        },
        PlannedAction::Pull { .. } => "pull".into(),
        PlannedAction::DeleteLocal { name, .. } => format!("delete {name}"),
        PlannedAction::DeleteRemote { remote, name } => format!("delete {remote}/{name}"),
    };
    format!("{} → {what}", s.label)
}

/// Preview line: "shared-ui → master (default) · other-repo → skip (no dev)".
pub fn preview_text(steps: &[PlannedStep]) -> String {
    const MAX: usize = 10;
    if steps.is_empty() {
        return "No submodules or other repositories to check out in.".into();
    }
    let mut parts: Vec<String> = steps.iter().take(MAX).map(step_line).collect();
    if steps.len() > MAX {
        parts.push(format!("… +{} more", steps.len() - MAX));
    }
    parts.join(" · ")
}

/// Recompute the dialog's preview note in the background.
fn refresh_preview(
    f: &mut FormDialog,
    roots: &[CheckoutRoot],
    name: &str,
    overrides: &DefaultOverrides,
    generation: &Rc<Cell<u64>>,
    cx: &mut Context<FormDialog>,
) {
    let opts = CheckoutOptions {
        submodules: f.check_value("subs"),
        create_tracking: f.check_value("track"),
        fallback_to_default: f.check_value("fallback"),
        overrides: overrides.clone(),
    };
    let repos = f.check_value("repos");
    generation.set(generation.get() + 1);
    let current = generation.get();
    if !opts.submodules && !repos {
        f.set_note("preview", "", Tone::Muted, cx);
        return;
    }
    f.set_note(
        "preview",
        "Checking which repositories have it…",
        Tone::Muted,
        cx,
    );
    let roots: Vec<CheckoutRoot> = if repos {
        roots.to_vec()
    } else {
        roots[..1].to_vec()
    };
    let name = name.to_string();
    let generation = generation.clone();
    cx.spawn(async move |this, cx| {
        let n = name.clone();
        let (steps, main_default) = cx
            .background_spawn(async move {
                let main = &roots[0];
                let o = opts.overrides.get(&canonical(&main.path)).cloned();
                let main_default = Repo::open(&main.path)
                    .ok()
                    .and_then(|r| r.default_branch(o.as_deref()))
                    .map(|d| d.name);
                let steps =
                    ym_git::multi::plan_checkout(&roots, &CheckoutGoal::Branch(n), &opts);
                (steps, main_default)
            })
            .await;
        this.update(cx, |f, cx| {
            if generation.get() == current {
                let mut text = String::new();
                if main_default.as_deref() == Some(name.as_str()) {
                    text.push_str(&format!(
                        "{name} is the default branch here, so the others switch to their own default branch.\n"
                    ));
                }
                text.push_str(&preview_text(&steps));
                f.set_note("preview", text, Tone::Info, cx);
            }
        })
        .ok();
    })
    .detach();
}

/// The checkout options with their Alt+key toggles.
fn with_options(spec: FormSpec, name: &str, cx: &App) -> FormSpec {
    let d = defaults(cx);
    spec.width(640.)
        .check_alt(
            "subs",
            format!("Also check out {name} in submodules that have it"),
            's',
            d.checkout_submodules,
        )
        .check_alt(
            "repos",
            format!("Also check out {name} in other repositories"),
            'r',
            d.checkout_other_repos,
        )
        .check_alt(
            "track",
            format!("Create a local tracking branch when only origin/{name} exists"),
            't',
            d.checkout_create_tracking,
        )
        .check_alt(
            "fallback",
            "Where it doesn't exist, check out the repository's default branch instead of skipping",
            'd',
            d.checkout_fallback_default,
        )
        .note("preview", "", Tone::Muted)
}

fn read_extras(v: &form::FormValues, cx: &mut App) -> Extras {
    let e = Extras {
        submodules: v.check("subs"),
        other_repos: v.check("repos"),
        create_tracking: v.check("track"),
        fallback_to_default: v.check("fallback"),
    };
    remember(cx, |d| {
        d.checkout_submodules = e.submodules;
        d.checkout_other_repos = e.other_repos;
        d.checkout_create_tracking = e.create_tracking;
        d.checkout_fallback_default = e.fallback_to_default;
    });
    e
}

/// Open a checkout dialog whose preview follows the option checkboxes.
fn open_checkout_form(
    ctx: &GitCtx,
    spec: FormSpec,
    name: &str,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(form::FormValues, &mut Window, &mut App) + 'static,
) {
    let roots = Rc::new(checkout_roots(ctx, true, false, cx));
    let overrides = Rc::new(default_overrides(cx));
    let generation = Rc::new(Cell::new(0u64));
    let name = name.to_string();
    let (r, o, g, n) = (
        roots.clone(),
        overrides.clone(),
        generation.clone(),
        name.clone(),
    );
    let form = form::open_with(
        spec,
        Some(Rc::new(move |f: &mut FormDialog, _key, _value, cx| {
            refresh_preview(f, &r, &n, &o, &g, cx)
        })),
        window,
        cx,
        on_confirm,
    );
    form.update(cx, |f, cx| {
        refresh_preview(f, &roots, &name, &overrides, &generation, cx)
    });
}

/// Check out the local branch `name` (dialog; Enter confirms).
pub fn checkout_branch_dialog(ctx: &GitCtx, name: &str, window: &mut Window, cx: &mut App) {
    let (ctx, name) = (ctx.clone(), name.to_string());
    window.defer(cx, move |window, cx| {
        checkout_branch_dialog_now(&ctx, &name, window, cx)
    });
}

fn checkout_branch_dialog_now(ctx: &GitCtx, name: &str, window: &mut Window, cx: &mut App) {
    let repo = ctx.model.read(cx).name.to_string();
    let spec = FormSpec::new(format!("Check out {name}"), "Checkout")
        .description(format!("Switches {repo} to the branch {name}."));
    let spec = with_options(spec, name, cx);
    let ctx2 = ctx.clone();
    let n = name.to_string();
    open_checkout_form(ctx, spec, name, window, cx, move |v, window, cx| {
        let extras = read_extras(&v, cx);
        run_checkout(
            &ctx2,
            vec![GitAction::CheckoutBranch { name: n.clone() }],
            n.clone(),
            extras,
            window,
            cx,
        );
    });
}

/// Check out remote branch `remote_ref` (`origin/x`) as a new local
/// tracking branch (dialog with the local name and the options).
pub fn checkout_remote_dialog(ctx: &GitCtx, remote_ref: &str, window: &mut Window, cx: &mut App) {
    let (ctx, remote_ref) = (ctx.clone(), remote_ref.to_string());
    window.defer(cx, move |window, cx| {
        checkout_remote_dialog_now(&ctx, &remote_ref, window, cx)
    });
}

fn checkout_remote_dialog_now(ctx: &GitCtx, remote_ref: &str, window: &mut Window, cx: &mut App) {
    let info = ctx.info(cx);
    let local = info
        .split_remote(remote_ref)
        .map(|(_, b)| b)
        .unwrap_or_else(|| remote_ref.to_string());
    let remote_ref = remote_ref.to_string();
    if let Some((remote, branch)) = info.split_remote(&remote_ref)
        && info.locals.contains(&branch)
    {
        let main_actions = super::checkout_and_pull(&info, remote, branch.clone());
        let repo = ctx.model.read(cx).name.to_string();
        let (title, button, desc) = if info.is_head(&branch) {
            (
                format!("Pull {branch}"),
                "Pull",
                format!("{branch} is checked out in {repo}: it is pulled from {remote_ref}."),
            )
        } else {
            (
                format!("Check out {branch}"),
                "Checkout & Pull",
                format!(
                    "{branch} already exists in {repo}: it is checked out and pulled from {remote_ref}."
                ),
            )
        };
        let spec = with_options(FormSpec::new(title, button).description(desc), &branch, cx);
        let ctx2 = ctx.clone();
        let b = branch.clone();
        open_checkout_form(ctx, spec, &branch, window, cx, move |v, window, cx| {
            let extras = read_extras(&v, cx);
            run_checkout(&ctx2, main_actions.clone(), b.clone(), extras, window, cx);
        });
        return;
    }
    let spec = FormSpec::new(format!("Check out {remote_ref}"), "Checkout")
        .description(format!(
            "Creates a local branch that tracks {remote_ref} and checks it out."
        ))
        .text(
            "name",
            "Local branch name",
            local.clone(),
            "branch name",
            TextRule::RefName {
                existing: info.locals.clone(),
                noun: "branch",
                force_key: None,
            },
        );
    let spec = with_options(spec, &local, cx);
    let ctx2 = ctx.clone();
    open_checkout_form(ctx, spec, &local, window, cx, move |v, window, cx| {
        let name = v.text("name");
        let extras = read_extras(&v, cx);
        let action = GitAction::CheckoutRemoteBranch {
            remote_branch: remote_ref.clone(),
            local: name.clone(),
        };
        if extras.any() {
            run_checkout(&ctx2, vec![action], name, extras, window, cx);
        } else {
            super::run_one(&ctx2, action, After::SelectRef(name), window, cx);
        }
    });
}

/// What a direct checkout acts on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckoutTarget {
    Local(String),
    /// `origin/x`
    Remote(String),
    /// The branch already checked out (only the extra repositories change).
    Head(String),
}

/// Check out `target` without a dialog, in submodules (and, with
/// `everywhere`, in all other repositories).
pub fn checkout_direct(
    ctx: &GitCtx,
    target: CheckoutTarget,
    everywhere: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let info = ctx.info(cx);
    let (action, name) = match target {
        CheckoutTarget::Local(n) => (Some(GitAction::CheckoutBranch { name: n.clone() }), n),
        CheckoutTarget::Head(n) => (None, n),
        CheckoutTarget::Remote(full) => {
            let local = info
                .split_remote(&full)
                .map(|(_, b)| b)
                .unwrap_or_else(|| full.clone());
            if info.is_head(&local) {
                (None, local)
            } else if info.locals.contains(&local) {
                (
                    Some(GitAction::CheckoutBranch {
                        name: local.clone(),
                    }),
                    local,
                )
            } else {
                (
                    Some(GitAction::CheckoutRemoteBranch {
                        remote_branch: full,
                        local: local.clone(),
                    }),
                    local,
                )
            }
        }
    };
    let d = defaults(cx);
    let extras = Extras {
        submodules: true,
        other_repos: everywhere,
        create_tracking: d.checkout_create_tracking,
        fallback_to_default: d.checkout_fallback_default,
    };
    run_checkout(ctx, action.into_iter().collect(), name, extras, window, cx);
}

// ---------------------------------------------------------------------------
// Check out default branches
// ---------------------------------------------------------------------------

/// Confirm dialog listing what every repository in scope will do, then
/// check out each one's default branch. `everywhere`: all repositories of
/// the list (else `ctx`'s repository); always with submodules.
pub fn checkout_defaults(ctx: &GitCtx, everywhere: bool, window: &mut Window, cx: &mut App) {
    let ctx = ctx.clone();
    window.defer(cx, move |window, cx| {
        checkout_defaults_now(&ctx, everywhere, window, cx)
    });
}

fn checkout_defaults_now(ctx: &GitCtx, everywhere: bool, window: &mut Window, cx: &mut App) {
    let roots = checkout_roots(ctx, everywhere, true, cx);
    let opts = CheckoutOptions {
        submodules: true,
        create_tracking: defaults(cx).checkout_create_tracking,
        fallback_to_default: false,
        overrides: default_overrides(cx),
    };
    let repo = ctx.model.read(cx).name.to_string();
    let spec = FormSpec::new("Check out default branches", "Checkout")
        .width(600.)
        .description(if everywhere {
            "Every repository of the list and their submodules switch to their own default branch."
                .to_string()
        } else {
            format!("{repo} and its submodules switch to their own default branch.")
        })
        .note(
            "plan",
            "Working out each repository's default branch…",
            Tone::Muted,
        );
    let ctx2 = ctx.clone();
    let (r, o) = (roots.clone(), opts.clone());
    let form = form::open(spec, window, cx, move |_, window, cx| {
        run_planned(
            &ctx2,
            r.clone(),
            CheckoutGoal::Defaults,
            o.clone(),
            Vec::new(),
            MultiKind::Defaults,
            window,
            cx,
        );
    });
    cx.spawn(async move |cx| {
        let steps = cx
            .background_spawn(async move {
                ym_git::multi::plan_checkout(&roots, &CheckoutGoal::Defaults, &opts)
            })
            .await;
        let text = if steps.is_empty() {
            "No repositories.".to_string()
        } else {
            steps
                .iter()
                .map(|s| format!("{}{}", "    ".repeat(s.depth), step_line(s)))
                .collect::<Vec<_>>()
                .join("\n")
        };
        form.update(cx, |f, cx| f.set_note("plan", text, Tone::Info, cx));
    })
    .detach();
}

// ---------------------------------------------------------------------------
// Default branch setting
// ---------------------------------------------------------------------------

/// "Set default branch…": automatic (shows what it resolves to) or a
/// branch of the user's choice, stored in the settings by path.
pub fn set_default_branch_dialog(path: PathBuf, label: String, window: &mut Window, cx: &mut App) {
    let current = default_override(&path, cx);
    let spec = FormSpec::new(format!("Default branch of {label}"), "Save")
        .description(
            "Used by “Check out default branches” and when checking out the default branch \
             in another repository.",
        )
        .radio(
            "mode",
            "",
            vec![
                SharedString::from("Automatic"),
                SharedString::from("This branch:"),
            ],
            usize::from(current.is_some()),
        )
        .text(
            "name",
            "Branch",
            current.clone().unwrap_or_default(),
            "e.g. dev",
            TextRule::Any,
        )
        .note("auto", "Automatic: resolving…", Tone::Muted)
        .note("branches", "", Tone::Muted);
    let key = path.clone();
    let had_override = current.is_some();
    let form = form::open(spec, window, cx, move |v, _, cx| {
        let name = v.text("name");
        // Typing a branch counts as choosing it, unless the user switched an
        // existing override back to automatic.
        let custom = !name.is_empty() && (v.choice("mode") == 1 || !had_override);
        let key = key.clone();
        Settings::update(cx, |s| s.set_default_branch(&key, custom.then_some(name)));
    });
    cx.spawn(async move |cx| {
        let (auto, branches) = cx
            .background_spawn(async move {
                let Ok(repo) = Repo::open(&path) else {
                    return (None, Vec::new());
                };
                let auto = repo.default_branch(None);
                let mut names: Vec<String> = repo
                    .load_snapshot(&Default::default())
                    .map(|s| {
                        s.refs
                            .iter()
                            .filter(|r| r.kind == ym_core::RefKind::LocalBranch)
                            .map(|r| r.name.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                names.sort();
                (auto, names)
            })
            .await;
        form.update(cx, |f, cx| {
            use ym_git::multi::DefaultSource as S;
            let text = match auto {
                Some(d) => format!(
                    "Automatic: {} (from {})",
                    d.name,
                    match d.source {
                        S::Gitmodules => "the parent's .gitmodules",
                        S::RemoteHead => "the remote's HEAD",
                        _ => "the first of main / master / dev / develop that exists",
                    }
                ),
                None => "Automatic: no default branch found".into(),
            };
            f.set_note("auto", text, Tone::Info, cx);
            if !branches.is_empty() {
                f.set_note(
                    "branches",
                    format!("Local branches: {}", branches.join(", ")),
                    Tone::Muted,
                    cx,
                );
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(label: &str, depth: usize, status: StepStatus) -> StepResult {
        StepResult {
            path: PathBuf::from(label),
            label: label.into(),
            depth,
            status,
        }
    }

    #[::core::prelude::v1::test]
    fn pull_summaries() {
        let res = vec![
            r("acme-web", 0, StepStatus::Done("pulled origin/main".into())),
            r("shared-ui", 1, StepStatus::Done("pulled origin/dev".into())),
            r(
                "shared-logic",
                1,
                StepStatus::Done("pulled origin/main".into()),
            ),
            r("vendor", 1, StepStatus::Skipped("detached".into())),
        ];
        assert_eq!(
            summary(&MultiKind::Pull, &res),
            "Pulled acme-web + 2 submodules (1 skipped: detached)"
        );
        let res = vec![
            r("app", 0, StepStatus::Done("already up to date".into())),
            r("a", 1, StepStatus::Done("pulled origin/dev".into())),
            r("b", 1, StepStatus::Done("already up to date".into())),
        ];
        assert_eq!(
            summary(&MultiKind::Pull, &res),
            "Pulled 1 submodule (2 already up to date)"
        );
        let res = vec![
            r("app", 0, StepStatus::Skipped("detached".into())),
            r("a", 1, StepStatus::Done("already up to date".into())),
            r("b", 1, StepStatus::Skipped("x has no upstream".into())),
        ];
        assert_eq!(
            summary(&MultiKind::Pull, &res),
            "Everything already up to date (2 skipped)"
        );
    }

    #[::core::prelude::v1::test]
    fn checkout_summary_and_preview() {
        let kind = MultiKind::Checkout { name: "dev".into() };
        let res = vec![
            r("app", 0, StepStatus::Done("checked out dev".into())),
            r("libs/ui", 1, StepStatus::Done("checked out dev".into())),
            r("other", 0, StepStatus::Unchanged("already on dev".into())),
            r("x", 0, StepStatus::Skipped("no branch dev".into())),
            r("y", 0, StepStatus::Skipped("no branch dev".into())),
        ];
        assert_eq!(
            summary(&kind, &res),
            "Checked out dev in app + 1 more (1 already on it, 2 skipped: branch not found)"
        );
        let step = |label: &str, action| PlannedStep {
            path: PathBuf::from(label),
            label: label.into(),
            depth: 1,
            action,
            via_default: label == "shared-logic",
        };
        let steps = vec![
            step("shared-ui", PlannedAction::Checkout { name: "dev".into() }),
            step(
                "shared-logic",
                PlannedAction::CreateTracking {
                    remote_branch: "origin/dev".into(),
                    local: "dev".into(),
                },
            ),
            step(
                "other-repo",
                PlannedAction::Skip {
                    reason: "no branch dev".into(),
                },
            ),
        ];
        assert_eq!(
            preview_text(&steps),
            "shared-ui → dev · shared-logic → dev (default), new tracking branch · other-repo → skip (no dev)"
        );
    }
}
