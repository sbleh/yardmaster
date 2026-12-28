//! Context menus for graph rows and ref badges.
//!
//! Single extension point: [`build`] receives what was right-clicked (row +
//! optional ref badge) and the repository model, and lists only the git
//! actions that apply to it. Items that open a dialog end in "…"; items whose
//! keyboard shortcut does the same thing on the selected row show it.
//! The dialogs and the action flow live in [`crate::git_actions`].

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::*;

use super::GraphView;
use super::pins;
use super::rows::{DisplayRow, RefBadge, RowKind};
use crate::actions::*;
use crate::git_actions::{self as ga, GitCtx, MergeKind, RepoInfo};
use crate::repo_model::RepoModel;
use ym_core::RepoOperation;

/// What the context menu was opened on.
#[derive(Clone, Debug)]
pub struct ContextTarget {
    /// Index of the row in the current display rows.
    pub row_index: usize,
    pub row: DisplayRow,
    /// The ref badge that was right-clicked, if any.
    pub badge: Option<RefBadge>,
    /// The graph view (selects the row on open).
    pub view: WeakEntity<GraphView>,
    /// The graph's focus handle: menu actions and shortcut hints resolve
    /// against it.
    pub focus: FocusHandle,
    /// Select the row when the menu opens (mouse); the keyboard menu opens
    /// on the selection already.
    pub select_on_open: bool,
}

/// The ref the selection-based shortcuts act on for a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowRef {
    Local(String),
    Remote(String),
    Tag(String),
    Commit(String),
}

/// What "Checkout" (shortcut) does on `row`: a local branch that is not
/// checked out, else a remote branch (as a new local branch), else the commit.
pub fn checkout_target(row: &DisplayRow, info: &RepoInfo) -> Option<RowRef> {
    if row.kind != RowKind::Commit {
        return None;
    }
    let mut remote = None;
    for b in &row.refs {
        match b {
            RefBadge::Local { name, is_head, .. } => {
                if *is_head || info.is_head(name) {
                    // Already checked out here.
                    return None;
                }
                return Some(RowRef::Local(name.to_string()));
            }
            RefBadge::Remote { name, .. } if remote.is_none() => remote = Some(name.to_string()),
            _ => {}
        }
    }
    Some(remote.map_or_else(|| RowRef::Commit(row.id.clone()), RowRef::Remote))
}

/// What "Checkout incl. submodules / in all repositories" (shortcuts) act
/// on for `row`: like [`checkout_target`], but the checked-out branch counts
/// too (then only the other repositories change). `None` for rows without
/// a branch.
pub fn multi_checkout_target(
    row: &DisplayRow,
    info: &RepoInfo,
) -> Option<ga::multi::CheckoutTarget> {
    use ga::multi::CheckoutTarget as T;
    if row.kind != RowKind::Commit {
        return None;
    }
    match checkout_target(row, info) {
        Some(RowRef::Local(n)) => Some(T::Local(n)),
        Some(RowRef::Remote(n)) => Some(T::Remote(n)),
        _ => row.refs.iter().find_map(|b| match b {
            RefBadge::Local { name, is_head, .. } if *is_head || info.is_head(name) => {
                Some(T::Head(name.to_string()))
            }
            _ => None,
        }),
    }
}

/// The two multi-repo checkout items for branch `target` (shortcut hints
/// when the selection shortcut acts on the same branch).
fn multi_checkout_items(
    items: &mut MenuItems,
    target: ga::multi::CheckoutTarget,
    row: &DisplayRow,
    ctx: &GitCtx,
    info: &RepoInfo,
) {
    let same = multi_checkout_target(row, info).as_ref() == Some(&target);
    let c = ctx.clone();
    let t = target.clone();
    items.act(
        "Checkout incl. submodules",
        same.then(|| Box::new(CheckoutWithSubmodules) as _),
        move |w, cx| ga::multi::checkout_direct(&c, t.clone(), false, w, cx),
    );
    let c = ctx.clone();
    items.act(
        "Checkout in all repositories",
        same.then(|| Box::new(CheckoutEverywhere) as _),
        move |w, cx| ga::multi::checkout_direct(&c, target.clone(), true, w, cx),
    );
}

/// What "Merge into current" (shortcut) merges for `row`.
pub fn merge_target(row: &DisplayRow, info: &RepoInfo, is_head_row: bool) -> Option<RowRef> {
    if row.kind != RowKind::Commit || is_head_row {
        return None;
    }
    let pick = |f: &dyn Fn(&RefBadge) -> Option<RowRef>| row.refs.iter().find_map(f);
    pick(&|b| match b {
        RefBadge::Local { name, .. } if !info.is_head(name) => {
            Some(RowRef::Local(name.to_string()))
        }
        _ => None,
    })
    .or_else(|| {
        pick(&|b| match b {
            RefBadge::Remote { name, .. } => Some(RowRef::Remote(name.to_string())),
            RefBadge::Local { name, remotes, .. } => remotes
                .first()
                .map(|r| RowRef::Remote(format!("{r}/{name}"))),
            _ => None,
        })
    })
    .or_else(|| {
        pick(&|b| match b {
            RefBadge::Tag { name, .. } => Some(RowRef::Tag(name.to_string())),
            _ => None,
        })
    })
    .or(Some(RowRef::Commit(row.id.clone())))
}

pub fn run_checkout(ctx: &GitCtx, row: &DisplayRow, r: RowRef, window: &mut Window, cx: &mut App) {
    match r {
        RowRef::Local(n) => ga::checkout_branch(ctx, &n, window, cx),
        RowRef::Remote(n) => ga::checkout_remote(ctx, &n, window, cx),
        RowRef::Tag(_) | RowRef::Commit(_) => {
            ga::checkout_commit(ctx, &row.id, &row.subject, window, cx)
        }
    }
}

pub fn run_merge(ctx: &GitCtx, r: RowRef, window: &mut Window, cx: &mut App) {
    let (t, k) = match r {
        RowRef::Local(n) => (n, MergeKind::Branch),
        RowRef::Remote(n) => (n, MergeKind::RemoteBranch),
        RowRef::Tag(n) => (n, MergeKind::Tag),
        RowRef::Commit(n) => (n, MergeKind::Commit),
    };
    ga::merge(ctx, &t, k, window, cx);
}

/// Build the menu for `target`.
pub fn build(
    menu: PopupMenu,
    target: &ContextTarget,
    model: &Entity<RepoModel>,
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let _ = window;
    let view = target.view.upgrade();
    let mut menu = menu.min_w(px(230.));
    if let Some(view) = &view
        && target.select_on_open
    {
        let ix = target.row_index;
        view.update(cx, |v, cx| v.select_for_menu(ix, cx));
    }
    menu = menu.action_context(target.focus.clone());
    let ctx = GitCtx::new(model.clone(), Some(target.view.clone()));
    let snapshot = model.read(cx).snapshot.clone();
    let info = RepoInfo::new(snapshot.as_deref());
    let head_target = snapshot
        .as_ref()
        .and_then(|s| s.head.target().map(str::to_string));
    let is_head_row = target.row.kind == RowKind::Commit
        && head_target.as_deref() == Some(target.row.id.as_str());
    let mut items = MenuItems::new(menu);

    // An operation in progress comes first everywhere.
    if info.operation == Some(RepoOperation::Merge) {
        items.label("Merge in progress");
        let c = ctx.clone();
        items.act("Continue merge", None, move |w, cx| {
            ga::merge_continue(&c, w, cx)
        });
        let c = ctx.clone();
        items.danger("Abort merge…", move |w, cx| ga::merge_abort(&c, w, cx));
        items.sep();
    }

    match &target.badge {
        Some(badge) => {
            badge_items(&mut items, badge, &target.row, &ctx, &info);
            pin_item(&mut items, badge, model, cx);
        }
        None => row_items(&mut items, target, &ctx, &info, is_head_row),
    }
    items.finish()
}

/// "Pin Branch to Lane" / "Unpin from Lane" for branch badges.
fn pin_item(items: &mut MenuItems, badge: &RefBadge, model: &Entity<RepoModel>, cx: &App) {
    let name = match badge {
        RefBadge::Local { name, .. } => pins::pin_name(name, None),
        RefBadge::Remote { name, remote } => pins::pin_name(name, Some(remote)),
        RefBadge::Tag { .. } | RefBadge::Stash { .. } => return,
    };
    let root = model.read(cx).root();
    let pinned = pins::is_pinned(&root, &name, cx);
    items.sep();
    let label = if pinned {
        format!("Unpin {name} from Lane")
    } else {
        format!("Pin {name} to Lane")
    };
    items.act(label, None, move |_, cx| pins::toggle_pin(&root, &name, cx));
}

/// Accumulates menu items, dropping leading / doubled separators. Owns the
/// menu in an `Option` so it can be moved through the builder methods.
struct MenuItems {
    menu: Option<PopupMenu>,
    pending_sep: bool,
    any: bool,
}

impl MenuItems {
    fn new(menu: PopupMenu) -> Self {
        Self {
            menu: Some(menu),
            pending_sep: false,
            any: false,
        }
    }
    fn finish(mut self) -> PopupMenu {
        self.menu.take().expect("menu")
    }
    fn map(&mut self, f: impl FnOnce(PopupMenu) -> PopupMenu) {
        let m = self.menu.take().expect("menu");
        self.menu = Some(f(m));
    }
    fn sep(&mut self) {
        self.pending_sep = self.any;
    }
    fn push(&mut self, item: PopupMenuItem) {
        if std::mem::take(&mut self.pending_sep) {
            self.map(|m| m.separator());
        }
        self.map(|m| m.item(item));
        self.any = true;
    }
    fn label(&mut self, text: impl Into<SharedString>) {
        self.sep();
        self.push(PopupMenuItem::label(text));
    }
    fn act(
        &mut self,
        label: impl Into<SharedString>,
        shortcut: Option<Box<dyn Action>>,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) {
        let mut item = PopupMenuItem::new(label).on_click(move |_, w, cx| f(w, cx));
        if let Some(a) = shortcut {
            item = item.action(a);
        }
        self.push(item);
    }
    fn danger(
        &mut self,
        label: impl Into<SharedString>,
        f: impl Fn(&mut Window, &mut App) + 'static,
    ) {
        self.push(
            PopupMenuItem::new(label)
                .danger()
                .on_click(move |_, w, cx| f(w, cx)),
        );
    }
    fn copy(&mut self, label: impl Into<SharedString>, text: impl Into<String>) {
        let text = text.into();
        self.act(label, None, move |_, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()))
        });
    }
}

fn row_items(
    items: &mut MenuItems,
    target: &ContextTarget,
    ctx: &GitCtx,
    info: &RepoInfo,
    is_head_row: bool,
) {
    let row = &target.row;
    let into = info.head.clone().unwrap_or_else(|| "HEAD".into());
    match row.kind {
        RowKind::Uncommitted => {
            let c = ctx.clone();
            items.act(
                "Stash changes…",
                Some(Box::new(StashChanges)),
                move |w, cx| ga::stash_push(&c, w, cx),
            );
            let view = target.view.clone();
            let ix = target.row_index;
            items.act("Open details", Some(Box::new(OpenDetails)), move |w, cx| {
                if let Some(v) = view.upgrade() {
                    v.update(cx, |v, cx| v.open_details_for(ix, w, cx));
                }
            });
        }
        RowKind::Stash => {
            if let Some(s) = &row.stash {
                stash_items(items, s.index, &s.message, &s.id, ctx);
            }
        }
        RowKind::Commit => {
            let id = row.id.clone();
            let short = row.short_id.to_string();
            let subject = row.subject.to_string();
            // Checkout: the shortcut acts on the row's branch if it has one.
            let shortcut_checkout = checkout_target(row, info);
            if !is_head_row || info.head.is_none() {
                let c = ctx.clone();
                let (i, s) = (id.clone(), subject.clone());
                let kbd: Option<Box<dyn Action>> =
                    matches!(shortcut_checkout, Some(RowRef::Commit(_)))
                        .then(|| Box::new(CheckoutSelected) as _);
                items.act(
                    format!("Checkout {short} (detached)…"),
                    kbd,
                    move |w, cx| ga::checkout_commit(&c, &i, &s, w, cx),
                );
            }
            let c = ctx.clone();
            let (i, label) = (id.clone(), format!("commit {short}"));
            items.act(
                "Create branch here…",
                Some(Box::new(CreateBranchAtSelected)),
                move |w, cx| ga::create_branch(&c, &i, &label, w, cx),
            );
            let c = ctx.clone();
            let (i, label) = (id.clone(), format!("commit {short}"));
            items.act(
                "Create tag here…",
                Some(Box::new(CreateTagAtSelected)),
                move |w, cx| ga::create_tag(&c, &i, &label, w, cx),
            );
            if !is_head_row {
                items.sep();
                let c = ctx.clone();
                let i = id.clone();
                let kbd: Option<Box<dyn Action>> = matches!(
                    merge_target(row, info, is_head_row),
                    Some(RowRef::Commit(_))
                )
                .then(|| Box::new(MergeSelectedIntoCurrent) as _);
                items.act(
                    format!("Merge {short} into {into}…"),
                    kbd,
                    move |w, cx| ga::merge(&c, &i, MergeKind::Commit, w, cx),
                );
                let c = ctx.clone();
                let (i, s) = (id.clone(), subject.clone());
                items.act(format!("Cherry-pick onto {into}…"), None, move |w, cx| {
                    ga::cherry_pick(&c, &i, &s, w, cx)
                });
            }
            let c = ctx.clone();
            let (i, s) = (id.clone(), subject.clone());
            items.act("Revert…", None, move |w, cx| {
                ga::revert(&c, &i, &s, w, cx)
            });
            if !is_head_row {
                let c = ctx.clone();
                let (i, label) = (id.clone(), format!("commit {short}"));
                items.act(format!("Reset {into} to here…"), None, move |w, cx| {
                    ga::reset(&c, &i, &label, w, cx)
                });
            }
            items.sep();
            items.act("Copy hash", Some(Box::new(CopyCommitHash)), {
                let id = id.clone();
                move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(id.clone()))
            });
            items.act(
                "Copy subject",
                Some(Box::new(CopyCommitSubject)),
                move |_, cx| cx.write_to_clipboard(ClipboardItem::new_string(subject.clone())),
            );
        }
    }
}

fn stash_items(items: &mut MenuItems, index: usize, message: &str, id: &str, ctx: &GitCtx) {
    let c = ctx.clone();
    items.act("Apply stash…", None, move |w, cx| {
        ga::stash_apply(&c, index, false, w, cx)
    });
    let c = ctx.clone();
    items.act("Pop stash…", None, move |w, cx| {
        ga::stash_apply(&c, index, true, w, cx)
    });
    let c = ctx.clone();
    items.act("Create branch from stash…", None, move |w, cx| {
        ga::stash_branch(&c, index, w, cx)
    });
    items.sep();
    let c = ctx.clone();
    let m = message.to_string();
    items.danger("Drop stash…", move |w, cx| {
        ga::stash_drop(&c, index, &m, w, cx)
    });
    items.sep();
    items.copy("Copy name", format!("stash@{{{index}}}"));
    items.copy("Copy hash", id.to_string());
}

fn badge_items(
    items: &mut MenuItems,
    badge: &RefBadge,
    row: &DisplayRow,
    ctx: &GitCtx,
    info: &RepoInfo,
) {
    let into = info.head.clone().unwrap_or_else(|| "HEAD".into());
    match badge {
        RefBadge::Local {
            name,
            is_head,
            remotes,
        } => {
            let name = name.to_string();
            let is_head = *is_head || info.is_head(&name);
            if !is_head {
                let c = ctx.clone();
                let n = name.clone();
                let kbd: Option<Box<dyn Action>> = (checkout_target(row, info)
                    == Some(RowRef::Local(name.clone())))
                .then(|| Box::new(CheckoutSelected) as _);
                items.act(format!("Checkout {name}…"), kbd, move |w, cx| {
                    ga::checkout_branch(&c, &n, w, cx)
                });
                multi_checkout_items(
                    items,
                    ga::multi::CheckoutTarget::Local(name.clone()),
                    row,
                    ctx,
                    info,
                );
                let c = ctx.clone();
                let n = name.clone();
                let kbd: Option<Box<dyn Action>> = (merge_target(row, info, false)
                    == Some(RowRef::Local(name.clone())))
                .then(|| Box::new(MergeSelectedIntoCurrent) as _);
                items.act(format!("Merge {name} into {into}…"), kbd, move |w, cx| {
                    ga::merge(&c, &n, MergeKind::Branch, w, cx)
                });
            }
            if is_head {
                multi_checkout_items(
                    items,
                    ga::multi::CheckoutTarget::Head(name.clone()),
                    row,
                    ctx,
                    info,
                );
            }
            let c = ctx.clone();
            let n = name.clone();
            items.act("Rename…", None, move |w, cx| {
                ga::rename_branch(&c, &n, w, cx)
            });
            if !is_head {
                let c = ctx.clone();
                let n = name.clone();
                items.danger("Delete…", move |w, cx| ga::delete_branch(&c, &n, w, cx));
            }
            items.sep();
            if !info.remotes.is_empty() {
                let c = ctx.clone();
                let n = name.clone();
                let kbd: Option<Box<dyn Action>> = is_head.then(|| Box::new(Push) as _);
                items.act("Push…", kbd, move |w, cx| ga::push_branch(&c, &n, w, cx));
            }
            if let Some((remote, rb)) = info.upstream(&name) {
                if is_head {
                    let c = ctx.clone();
                    items.act(
                        format!("Pull from {remote}/{rb}"),
                        Some(Box::new(Pull)),
                        move |w, cx| ga::pull_current(&c, w, cx),
                    );
                    let c = ctx.clone();
                    items.act(
                        "Pull incl. submodules",
                        Some(Box::new(PullWithSubmodules)),
                        move |w, cx| ga::multi::pull_with_submodules(&c, w, cx),
                    );
                } else {
                    let c = ctx.clone();
                    let n = name.clone();
                    items.act(
                        format!("Fetch into {name} (fast-forward from {remote}/{rb})"),
                        None,
                        move |w, cx| ga::fetch_into_local(&c, &n, w, cx),
                    );
                }
            }
            let c = ctx.clone();
            let n = name.clone();
            items.act(
                format!("Create branch from {name}…"),
                None,
                move |w, cx| ga::create_branch(&c, &n, &n, w, cx),
            );
            items.sep();
            items.copy("Copy name", name.clone());
            // Combined `dev|origin` badge: the remote branches too.
            for r in remotes {
                let full = format!("{r}/{name}");
                items.label(full.clone());
                remote_items(items, &full, row, ctx, info, true);
            }
        }
        RefBadge::Remote { name, .. } => remote_items(items, name, row, ctx, info, false),
        RefBadge::Tag { name, .. } => {
            let name = name.to_string();
            if !info.remotes.is_empty() {
                let c = ctx.clone();
                let n = name.clone();
                items.act("Push tag…", None, move |w, cx| {
                    ga::push_tag(&c, &n, w, cx)
                });
            }
            let c = ctx.clone();
            let n = name.clone();
            items.act(
                format!("Merge {name} into {into}…"),
                None,
                move |w, cx| ga::merge(&c, &n, MergeKind::Tag, w, cx),
            );
            let c = ctx.clone();
            let n = name.clone();
            items.act(
                format!("Create branch from {name}…"),
                None,
                move |w, cx| ga::create_branch(&c, &n, &format!("tag {n}"), w, cx),
            );
            items.sep();
            let c = ctx.clone();
            let n = name.clone();
            items.danger("Delete tag…", move |w, cx| ga::delete_tag(&c, &n, w, cx));
            items.sep();
            items.copy("Copy name", name);
        }
        RefBadge::Stash { index, .. } => {
            let (msg, id) = row
                .stash
                .as_ref()
                .map(|s| (s.message.clone(), s.id.clone()))
                .unwrap_or_else(|| (row.subject.to_string(), row.id.clone()));
            stash_items(items, *index, &msg, &id, ctx);
        }
    }
}

/// Items for remote branch `full` (`origin/x`). `combined`: shown under the
/// local branch of the same name (skip what the local section offers).
fn remote_items(
    items: &mut MenuItems,
    full: &str,
    row: &DisplayRow,
    ctx: &GitCtx,
    info: &RepoInfo,
    combined: bool,
) {
    let into = info.head.clone().unwrap_or_else(|| "HEAD".into());
    let full = full.to_string();
    let local = info.split_remote(&full).map(|(_, b)| b).unwrap_or_default();
    let local_exists = info.locals.contains(&local);
    if !combined && local_exists {
        let c = ctx.clone();
        let f = full.clone();
        let kbd: Option<Box<dyn Action>> = (checkout_target(row, info)
            == Some(RowRef::Remote(full.clone())))
        .then(|| Box::new(CheckoutSelected) as _);
        let label = if info.is_head(&local) {
            format!("Pull {local} from {full}…")
        } else {
            format!("Checkout {local} and pull {full}…")
        };
        items.act(&label, kbd, move |w, cx| ga::checkout_remote(&c, &f, w, cx));
    }
    if !combined && !local_exists {
        let c = ctx.clone();
        let f = full.clone();
        let kbd: Option<Box<dyn Action>> = (checkout_target(row, info)
            == Some(RowRef::Remote(full.clone())))
        .then(|| Box::new(CheckoutSelected) as _);
        items.act("Checkout as new local branch…", kbd, move |w, cx| {
            ga::checkout_remote(&c, &f, w, cx)
        });
        multi_checkout_items(
            items,
            ga::multi::CheckoutTarget::Remote(full.clone()),
            row,
            ctx,
            info,
        );
    }
    if !info.is_head(&local) || !combined {
        let c = ctx.clone();
        let f = full.clone();
        let kbd: Option<Box<dyn Action>> = (merge_target(row, info, false)
            == Some(RowRef::Remote(full.clone())))
        .then(|| Box::new(MergeSelectedIntoCurrent) as _);
        items.act(format!("Merge {full} into {into}…"), kbd, move |w, cx| {
            ga::merge(&c, &f, MergeKind::RemoteBranch, w, cx)
        });
    }
    if local_exists && !info.is_head(&local) {
        let c = ctx.clone();
        let f = full.clone();
        items.act(format!("Fetch into {local}…"), None, move |w, cx| {
            ga::fetch_remote_into_local(&c, &f, w, cx)
        });
    }
    let c = ctx.clone();
    let f = full.clone();
    items.danger("Delete remote branch…", move |w, cx| {
        ga::delete_remote_branch(&c, &f, w, cx)
    });
    if !combined {
        items.sep();
        items.copy("Copy name", full);
    }
}
