//! The commit details panel: summary (hash, parents, author/committer,
//! refs, message), changed files (tree or list) and the diff viewer.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::{Diff, DiffFile, DiffMode, DiffState};
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{
    ActiveTheme as _, IconName, Sizable as _, h_flex, h_resizable, resizable_panel, v_flex,
    v_resizable,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_core::*;

use super::diff::to_patch;
use super::files::{FileEntry, kind_color, kind_label, kind_letter, list_entries, tree_entries};
use crate::actions::{NextFile, PreviousFile, ToggleDiffLayout};
use crate::graph_view::format::long_date;
use crate::graph_view::refs::badge;
use crate::graph_view::rows::{DisplayRow, RowKind};
use crate::repo_model::RepoModel;
use crate::settings::Settings;
use crate::settings::graph::{DetailsPosition, FileViewMode};

/// What to show.
#[derive(Clone, Debug)]
pub struct DetailsRequest {
    pub target: DiffTarget,
    /// The row (single) or `[older, newer]` (comparison).
    pub rows: Vec<DisplayRow>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DetailsEvent {
    Close,
    /// Select a commit in the graph (full or abbreviated id).
    SelectCommit(Oid),
    OpenRepository(PathBuf),
}

enum Load<T> {
    Idle,
    Loading,
    Loaded(T),
    Failed(String),
}

pub struct DetailsPanel {
    model: Entity<RepoModel>,
    request: Option<DetailsRequest>,
    details: Load<Arc<CommitDetails>>,
    details_task: Option<Task<()>>,
    /// Ordered file indices for next/previous navigation.
    selected_file: Option<usize>,
    diff: Load<(Arc<FileDiff>, Option<Entity<DiffState>>)>,
    diff_task: Option<Task<()>>,
    collapsed: HashSet<String>,
    summary_scroll: ScrollHandle,
}

impl EventEmitter<DetailsEvent> for DetailsPanel {}

impl DetailsPanel {
    pub fn new(model: Entity<RepoModel>, _window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self {
            model,
            request: None,
            details: Load::Idle,
            details_task: None,
            selected_file: None,
            diff: Load::Idle,
            diff_task: None,
            collapsed: HashSet::new(),
            summary_scroll: ScrollHandle::new(),
        }
    }

    /// Show `request`. With `force`, reload even if the target is unchanged
    /// (keeps the old content visible meanwhile).
    pub fn show(&mut self, request: DetailsRequest, force: bool, cx: &mut Context<Self>) {
        let same = self
            .request
            .as_ref()
            .is_some_and(|r| r.target == request.target);
        // Uncommitted / working tree targets change without the id changing.
        let volatile = matches!(
            request.target,
            DiffTarget::Uncommitted | DiffTarget::CommitToWorkingTree(_)
        );
        self.request = Some(request.clone());
        if same && !(force && volatile) {
            cx.notify();
            return;
        }
        if !same {
            self.details = Load::Loading;
            self.selected_file = None;
            self.diff = Load::Idle;
            self.diff_task = None;
            self.collapsed.clear();
        }
        let task = self.model.read(cx).details(request.target.clone(), cx);
        let keep_file = same.then(|| self.selected_path()).flatten();
        self.details_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                match result {
                    Ok(details) => {
                        let details = Arc::new(details);
                        let changed = match &this.details {
                            Load::Loaded(old) => **old != *details,
                            _ => true,
                        };
                        if changed {
                            this.details = Load::Loaded(details.clone());
                            // Keep the selected file if it still exists, else pick the first.
                            let order = this.file_order(&details, cx);
                            let pick = keep_file
                                .and_then(|p| details.files.iter().position(|f| f.path == p))
                                .or(order.first().copied());
                            this.selected_file = None;
                            if let Some(i) = pick {
                                this.select_file(i, cx);
                            }
                        }
                    }
                    Err(e) => this.details = Load::Failed(e),
                }
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn selected_path(&self) -> Option<String> {
        match &self.details {
            Load::Loaded(d) => self
                .selected_file
                .and_then(|i| d.files.get(i))
                .map(|f| f.path.clone()),
            _ => None,
        }
    }

    fn file_order(&self, details: &CommitDetails, cx: &App) -> Vec<usize> {
        let entries = match Settings::get(cx).graph.file_view {
            FileViewMode::Tree => tree_entries(&details.files, &HashSet::new()),
            FileViewMode::List => list_entries(&details.files),
        };
        entries
            .into_iter()
            .filter_map(|e| match e {
                FileEntry::File { index, .. } => Some(index),
                _ => None,
            })
            .collect()
    }

    fn select_file(&mut self, index: usize, cx: &mut Context<Self>) {
        let (Some(request), Load::Loaded(details)) = (&self.request, &self.details) else {
            return;
        };
        let Some(file) = details.files.get(index).cloned() else {
            return;
        };
        if self.selected_file == Some(index) {
            return;
        }
        self.selected_file = Some(index);
        if file.binary {
            self.diff = Load::Idle;
            self.diff_task = None;
            cx.notify();
            return;
        }
        self.diff = Load::Loading;
        let task = self
            .model
            .read(cx)
            .file_diff(request.target.clone(), file.path.clone(), cx);
        self.diff_task = Some(cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |this, cx| {
                if this.selected_file != Some(index) {
                    return;
                }
                this.diff =
                    match result {
                        Ok(diff) => {
                            let patch = to_patch(&diff, Some(&file));
                            let state = DiffFile::parse(&patch).ok().filter(|f| !f.is_empty()).map(
                                |files| {
                                    let side = Settings::get(cx).graph.diff_side_by_side;
                                    cx.new(|cx| {
                                        DiffState::new(files, cx).with_mode(if side {
                                            DiffMode::Split
                                        } else {
                                            DiffMode::Unified
                                        })
                                    })
                                },
                            );
                            Load::Loaded((Arc::new(diff), state))
                        }
                        Err(e) => Load::Failed(e),
                    };
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn step_file(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Load::Loaded(details) = &self.details else {
            return;
        };
        let order = self.file_order(&details.clone(), cx);
        if order.is_empty() {
            return;
        }
        let pos = self
            .selected_file
            .and_then(|s| order.iter().position(|&i| i == s))
            .map_or(0, |p| {
                (p as isize + delta).clamp(0, order.len() as isize - 1) as usize
            });
        self.select_file(order[pos], cx);
    }

    fn toggle_layout(&mut self, cx: &mut Context<Self>) {
        Settings::update(cx, |s| {
            s.graph.diff_side_by_side = !s.graph.diff_side_by_side
        });
        let side = Settings::get(cx).graph.diff_side_by_side;
        if let Load::Loaded((_, Some(state))) = &self.diff {
            state.update(cx, |s, cx| {
                s.set_mode(
                    if side {
                        DiffMode::Split
                    } else {
                        DiffMode::Unified
                    },
                    cx,
                )
            });
        }
        cx.notify();
    }

    /// Handle panel actions forwarded from the graph view.
    pub fn handle_action(
        &mut self,
        action: &dyn Action,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let any = action.as_any();
        if any.is::<NextFile>() {
            self.step_file(1, cx);
        } else if any.is::<PreviousFile>() {
            self.step_file(-1, cx);
        } else if any.is::<ToggleDiffLayout>() {
            self.toggle_layout(cx);
        }
    }

    // ---------------------------------------------------------------------
    // Rendering
    // ---------------------------------------------------------------------

    fn title(&self) -> SharedString {
        let Some(req) = &self.request else {
            return "".into();
        };
        match (&req.target, req.rows.as_slice()) {
            (DiffTarget::Uncommitted, _) => "Uncommitted changes".into(),
            (DiffTarget::Stash { .. }, [row]) => format!("Stash · {}", row.subject).into(),
            (DiffTarget::Commit(_), [row]) => format!("Commit {}", row.short_id).into(),
            (_, [older, newer]) => {
                let new = if newer.kind == RowKind::Uncommitted {
                    "working tree".to_string()
                } else {
                    newer.short_id.to_string()
                };
                format!("Compare {} → {}", older.short_id, new).into()
            }
            _ => "Details".into(),
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let g = &Settings::get(cx).graph;
        let tree = g.file_view == FileViewMode::Tree;
        let side = g.diff_side_by_side;
        h_flex()
            .h(px(34.))
            .flex_none()
            .px_2()
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .bg(theme.table_head)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .pl_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(13.))
                    .child(self.title()),
            )
            .child(
                Button::new("file-view")
                    .label(if tree { "Tree" } else { "List" })
                    .icon(if tree {
                        IconName::FolderOpen
                    } else {
                        IconName::Menu
                    })
                    .xsmall()
                    .ghost()
                    .tooltip("Toggle file tree / list")
                    .on_click(cx.listener(|_, _, _, cx| {
                        Settings::update(cx, |s| {
                            s.graph.file_view = match s.graph.file_view {
                                FileViewMode::Tree => FileViewMode::List,
                                FileViewMode::List => FileViewMode::Tree,
                            }
                        });
                        cx.notify();
                    })),
            )
            .child(
                Button::new("diff-layout")
                    .label(if side { "Side by side" } else { "Unified" })
                    .icon(IconName::PanelRight)
                    .xsmall()
                    .ghost()
                    .tooltip("Toggle unified / side-by-side diff (Ctrl/Cmd+Alt+D)")
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_layout(cx))),
            )
            .child(
                Button::new("file-prev")
                    .icon(IconName::ChevronUp)
                    .xsmall()
                    .ghost()
                    .tooltip("Previous file ([ or Alt+Up)")
                    .on_click(cx.listener(|this, _, _, cx| this.step_file(-1, cx))),
            )
            .child(
                Button::new("file-next")
                    .icon(IconName::ChevronDown)
                    .xsmall()
                    .ghost()
                    .tooltip("Next file (] or Alt+Down)")
                    .on_click(cx.listener(|this, _, _, cx| this.step_file(1, cx))),
            )
            .child(
                Button::new("details-close")
                    .icon(IconName::Close)
                    .xsmall()
                    .ghost()
                    .tooltip("Close (Esc)")
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(DetailsEvent::Close))),
            )
    }

    fn render_summary(&self, details: &CommitDetails, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let req = self.request.as_ref().expect("request");
        let label = |t: &'static str| {
            div()
                .w(px(78.))
                .flex_none()
                .text_color(theme.muted_foreground)
                .child(t)
        };
        let mono = theme.mono_font_family.clone();
        let mut col = v_flex().gap(px(3.)).text_size(px(12.5));

        match (&req.target, details.commit.as_ref()) {
            (DiffTarget::Commit(_), Some(c)) => {
                let hash = c.id.clone();
                col = col.child(
                    h_flex()
                        .child(label("Commit"))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(mono.clone())
                                .child(c.id.clone()),
                        )
                        .child(
                            Button::new("copy-hash")
                                .icon(IconName::Copy)
                                .xsmall()
                                .ghost()
                                .ml_1()
                                .tooltip("Copy hash")
                                .on_click(move |_, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(hash.clone()))
                                }),
                        ),
                );
                let mut parents = h_flex().gap_2().child(label("Parents"));
                if c.parents.is_empty() {
                    parents = parents.child(div().text_color(theme.muted_foreground).child("None"));
                }
                for (i, p) in c.parents.iter().enumerate() {
                    let id = p.clone();
                    parents = parents.child(
                        div()
                            .id(("parent", i))
                            .font_family(mono.clone())
                            .text_color(theme.link)
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .child(short_oid(p, 8).to_string())
                            .on_click(cx.listener(move |_, _, _, cx| {
                                cx.emit(DetailsEvent::SelectCommit(id.clone()))
                            })),
                    );
                }
                col = col.child(parents);
                col = col.child(
                    h_flex()
                        .child(label("Author"))
                        .child(format!("{} <{}>", c.author_name, c.author_email)),
                );
                col = col.child(
                    h_flex()
                        .child(label("Date"))
                        .child(long_date(c.author_time)),
                );
                if c.committer_name != c.author_name || c.committer_email != c.author_email {
                    col = col.child(
                        h_flex()
                            .child(label("Committer"))
                            .child(format!("{} <{}>", c.committer_name, c.committer_email)),
                    );
                }
                if c.committer_time != c.author_time {
                    col = col.child(
                        h_flex()
                            .child(label("Committed"))
                            .child(long_date(c.committer_time)),
                    );
                }
                if let Some(row) = req.rows.first()
                    && !row.refs.is_empty()
                {
                    let mut refs = h_flex().gap_1().flex_wrap().child(label("Refs"));
                    for b in &row.refs {
                        refs = refs.child(badge(b, theme.primary, cx));
                    }
                    col = col.child(refs);
                }
            }
            (DiffTarget::Uncommitted, _) => {
                col =
                    col.child(div().text_color(theme.muted_foreground).child(
                        "All uncommitted changes in the working tree and index, against HEAD.",
                    ));
            }
            (DiffTarget::Stash { id, base, .. }, _) => {
                let row = req.rows.first();
                col = col
                    .child(
                        h_flex().child(label("Stash")).child(
                            row.and_then(|r| r.refs.first())
                                .map(|b| b.label())
                                .unwrap_or_default(),
                        ),
                    )
                    .child(
                        h_flex()
                            .child(label("Commit"))
                            .child(div().font_family(mono.clone()).child(id.clone())),
                    )
                    .child(
                        h_flex().child(label("Base")).child(
                            div()
                                .id("stash-base")
                                .font_family(mono.clone())
                                .text_color(theme.link)
                                .cursor_pointer()
                                .child(short_oid(base, 8).to_string())
                                .on_click({
                                    let base = base.clone();
                                    cx.listener(move |_, _, _, cx| {
                                        cx.emit(DetailsEvent::SelectCommit(base.clone()))
                                    })
                                }),
                        ),
                    );
                if let Some(r) = row {
                    col = col
                        .child(
                            h_flex()
                                .child(label("Author"))
                                .child(format!("{} <{}>", r.author, r.author_email)),
                        )
                        .child(h_flex().child(label("Date")).child(long_date(r.time)));
                }
            }
            (_, _) => {
                if let [older, newer] = req.rows.as_slice() {
                    let new = if newer.kind == RowKind::Uncommitted {
                        "the working tree".to_string()
                    } else {
                        format!("{} ({})", newer.short_id, newer.subject)
                    };
                    col = col.child(div().text_color(theme.muted_foreground).child(format!(
                        "All changes from {} ({}) to {new}.",
                        older.short_id, older.subject
                    )));
                }
            }
        }

        let message = details.message.trim_end().to_string();
        if !message.is_empty() && !matches!(req.target, DiffTarget::Uncommitted) {
            let mut lines = message.splitn(2, '\n');
            let subject = lines.next().unwrap_or_default().to_string();
            let body = lines.next().unwrap_or_default().trim().to_string();
            col = col.child(
                v_flex()
                    .mt_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(13.))
                            .child(subject),
                    )
                    .when(!body.is_empty(), |d| {
                        d.child(div().text_color(theme.foreground.opacity(0.85)).child(body))
                    }),
            );
        }
        col.into_any_element()
    }

    fn render_files(&self, details: &CommitDetails, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mode = Settings::get(cx).graph.file_view;
        let entries = match mode {
            FileViewMode::Tree => tree_entries(&details.files, &self.collapsed),
            FileViewMode::List => list_entries(&details.files),
        };
        let (adds, dels) = details.files.iter().fold((0u32, 0u32), |(a, d), f| {
            (a + f.additions.unwrap_or(0), d + f.deletions.unwrap_or(0))
        });
        let n = details.files.len();
        let mut col = v_flex().gap(px(1.)).child(
            h_flex()
                .gap_2()
                .py_1()
                .text_size(px(12.))
                .text_color(theme.muted_foreground)
                .child(format!("{n} file{} changed", if n == 1 { "" } else { "s" }))
                .child(div().text_color(theme.green).child(format!("+{adds}")))
                .child(div().text_color(theme.red).child(format!("−{dels}"))),
        );
        if n == 0 {
            col = col.child(
                div()
                    .text_size(px(12.))
                    .text_color(theme.muted_foreground)
                    .child("No file changes."),
            );
        }
        let root = self.model.read(cx).root();
        for (i, e) in entries.into_iter().enumerate() {
            match e {
                FileEntry::Dir {
                    name,
                    path,
                    depth,
                    collapsed,
                } => {
                    col = col.child(
                        h_flex()
                            .id(("dir", i))
                            .h(px(22.))
                            .pl(px(4. + depth as f32 * 14.))
                            .gap_1()
                            .rounded(px(4.))
                            .text_size(px(12.5))
                            .text_color(theme.muted_foreground)
                            .cursor_pointer()
                            .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                            .child(
                                gpui_kit::component::Icon::new(if collapsed {
                                    IconName::ChevronRight
                                } else {
                                    IconName::ChevronDown
                                })
                                .xsmall(),
                            )
                            .child(gpui_kit::component::Icon::new(IconName::Folder).xsmall())
                            .child(name)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.collapsed.remove(&path) {
                                    this.collapsed.insert(path.clone());
                                }
                                cx.notify();
                            })),
                    );
                }
                FileEntry::File { index, name, depth } => {
                    let f = &details.files[index];
                    let selected = self.selected_file == Some(index);
                    let color = kind_color(f.kind, &theme);
                    let mut tip = format!("{} · {}", kind_label(f.kind), f.path);
                    if let Some(old) = &f.old_path {
                        tip = format!("{} · {} → {}", kind_label(f.kind), old, f.path);
                    }
                    if f.binary {
                        tip.push_str("\nBinary file");
                    }
                    let tip: SharedString = tip.into();
                    let sub_path = f.submodule.then(|| root.join(&f.path));
                    col = col.child(
                        h_flex()
                            .id(("file", index))
                            .h(px(22.))
                            .pl(px(4. + depth as f32 * 14.))
                            .pr_1()
                            .gap(px(6.))
                            .rounded(px(4.))
                            .text_size(px(12.5))
                            .cursor_pointer()
                            .when(selected, |d| d.bg(theme.primary.opacity(0.22)))
                            .when(!selected, |d| {
                                d.hover(|s| s.bg(theme.foreground.opacity(0.05)))
                            })
                            .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            .child(
                                div()
                                    .w(px(14.))
                                    .flex_none()
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(color)
                                    .child(kind_letter(f.kind)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(if f.kind == ChangeKind::Deleted {
                                        theme.muted_foreground
                                    } else {
                                        theme.foreground
                                    })
                                    .when(f.kind == ChangeKind::Deleted, |d| d.line_through())
                                    .child(name),
                            )
                            .when(f.submodule, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .px_1()
                                        .rounded(px(3.))
                                        .border_1()
                                        .border_color(theme.info.opacity(0.6))
                                        .text_color(theme.info)
                                        .child("submodule"),
                                )
                            })
                            .when(f.binary, |d| {
                                d.child(
                                    div()
                                        .text_size(px(10.5))
                                        .text_color(theme.muted_foreground)
                                        .child("bin"),
                                )
                            })
                            .when_some(f.additions.filter(|_| !f.binary), |d, a| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme.green)
                                        .child(format!("+{a}")),
                                )
                            })
                            .when_some(f.deletions.filter(|_| !f.binary), |d, x| {
                                d.child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(theme.red)
                                        .child(format!("−{x}")),
                                )
                            })
                            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                                if e.click_count() >= 2
                                    && let Some(p) = &sub_path
                                {
                                    cx.emit(DetailsEvent::OpenRepository(p.clone()));
                                    return;
                                }
                                this.select_file(index, cx);
                            })),
                    );
                }
            }
        }
        col.into_any_element()
    }

    fn render_diff(&self, details: &CommitDetails, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let placeholder = |text: String| {
            v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap_2()
                .text_size(px(12.5))
                .text_color(theme.muted_foreground)
                .child(text)
                .into_any_element()
        };
        let Some(file) = self.selected_file.and_then(|i| details.files.get(i)) else {
            return placeholder(if details.files.is_empty() {
                "Nothing to show.".into()
            } else {
                "Select a file to view its changes.".into()
            });
        };
        let header = h_flex()
            .h(px(28.))
            .flex_none()
            .px_2()
            .gap_2()
            .border_b_1()
            .border_color(theme.border)
            .text_size(px(12.))
            .child(
                div()
                    .text_color(kind_color(file.kind, &theme))
                    .font_weight(FontWeight::BOLD)
                    .child(kind_letter(file.kind)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme.mono_font_family.clone())
                    .child(match &file.old_path {
                        Some(old) => format!("{old} → {}", file.path),
                        None => file.path.clone(),
                    }),
            );
        let body: AnyElement = if file.binary {
            placeholder("Binary file — no textual diff available.".into())
        } else {
            match &self.diff {
                Load::Idle | Load::Loading => v_flex()
                    .size_full()
                    .items_center()
                    .justify_center()
                    .child(
                        h_flex()
                            .gap_2()
                            .text_color(theme.muted_foreground)
                            .child(Spinner::new().small())
                            .child("Loading diff…"),
                    )
                    .into_any_element(),
                Load::Failed(e) => placeholder(format!("Could not load diff: {e}")),
                Load::Loaded((diff, state)) => {
                    let mut stack = v_flex().size_full();
                    if file.submodule {
                        stack = stack.child(
                            div()
                                .px_3()
                                .py_1()
                                .text_size(px(12.))
                                .bg(theme.info.opacity(0.12))
                                .text_color(theme.info)
                                .child("Submodule pointer change — double-click the file to open the submodule."),
                        );
                    }
                    match state {
                        Some(state) if !diff.hunks.is_empty() => {
                            let highlight = Settings::get(cx).graph.diff_syntax_highlight;
                            stack = stack.child(
                                div().flex_1().min_h_0().child(
                                    Diff::new(state)
                                        .header_visible(false)
                                        .syntax_highlight(highlight)
                                        .size_full(),
                                ),
                            );
                        }
                        _ => {
                            stack = stack.child(placeholder(if diff.binary {
                                "Binary file — no textual diff available.".into()
                            } else {
                                "No textual changes (mode or rename only).".into()
                            }));
                        }
                    }
                    stack.into_any_element()
                }
            }
        };
        v_flex()
            .size_full()
            .child(header)
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }
}

impl Render for DetailsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let content: AnyElement = match &self.details {
            Load::Idle => div().into_any_element(),
            Load::Loading => {
                let what = match self.request.as_ref().map(|r| &r.target) {
                    Some(DiffTarget::Uncommitted) => "Loading uncommitted changes…",
                    Some(DiffTarget::Range { .. } | DiffTarget::CommitToWorkingTree(_)) => {
                        "Loading comparison…"
                    }
                    _ => "Loading commit details…",
                };
                h_flex()
                    .size_full()
                    .justify_center()
                    .gap_2()
                    .text_color(theme.muted_foreground)
                    .child(Spinner::new().small())
                    .child(what)
                    .into_any_element()
            }
            Load::Failed(e) => v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .text_color(theme.danger)
                .child(format!("Could not load details: {e}"))
                .into_any_element(),
            Load::Loaded(details) => {
                let details = details.clone();
                let left = div()
                    .id("details-left")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.summary_scroll)
                    .p_3()
                    .child(self.render_summary(&details, cx))
                    .child(div().mt_3().child(self.render_files(&details, cx)));
                let diff = self.render_diff(&details, cx);
                // Docked right the panel is narrow: stack summary above the diff.
                if Settings::get(cx).graph.details_position == DetailsPosition::Right {
                    v_resizable("details-split-v")
                        .child(
                            resizable_panel()
                                .size(px(300.))
                                .size_range(px(120.)..px(1200.))
                                .child(left),
                        )
                        .child(resizable_panel().child(diff))
                        .into_any_element()
                } else {
                    h_resizable("details-split")
                        .child(
                            resizable_panel()
                                .size(px(380.))
                                .size_range(px(220.)..px(1200.))
                                .child(left),
                        )
                        .child(resizable_panel().child(diff))
                        .into_any_element()
                }
            }
        };
        v_flex()
            .size_full()
            .bg(theme.background)
            .border_t_1()
            .border_color(theme.border)
            .child(self.render_header(cx))
            .child(div().flex_1().min_h_0().child(content))
    }
}
