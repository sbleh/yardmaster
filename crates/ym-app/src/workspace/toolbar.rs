//! Controls bar above the graph: branch filter, remote-branches toggle and
//! icon buttons (find, fetch, refresh, settings).

use gpui_kit::component::Disableable as _;
use gpui_kit::component::Selectable as _;
use gpui_kit::component::button::ButtonGroup;
use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::combobox::{Combobox, ComboboxEvent, ComboboxState};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::searchable_list::{SearchableGroup, SearchableVec};
use gpui_kit::component::switch::Switch;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_core::{BranchFilter, RefKind};

use super::util::{Lucide, icon, spinner};
use crate::actions::*;
use crate::repo_model::{FetchState, RepoModel};
use crate::settings::{Settings, keymap};

type BranchList = SearchableVec<SearchableGroup<SharedString>>;

pub struct Toolbar {
    model: Option<Entity<RepoModel>>,
    branches: Entity<ComboboxState<BranchList>>,
    /// Ref names currently offered (to avoid resetting the list needlessly).
    offered: Vec<SharedString>,
    /// Branch pattern rules of the active repository (comma-separated globs).
    patterns: Entity<InputState>,
    _subs: Vec<Subscription>,
}

/// Editing in the toolbar finished: focus goes back to the graph.
pub enum ToolbarEvent {
    Done,
}

impl EventEmitter<ToolbarEvent> for Toolbar {}

impl Toolbar {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let branches = cx.new(|cx| {
            ComboboxState::new(BranchList::new(Vec::new()), Vec::new(), window, cx)
                .multiple(true)
                .searchable(true)
        });
        let sub = cx.subscribe_in(&branches, window, |this, _, event, _, cx| {
            if let ComboboxEvent::Change(values) = event {
                this.apply_filter(values.clone(), cx);
            }
        });
        let patterns = cx
            .new(|cx| InputState::new(window, cx).placeholder("Patterns, e.g. alice/*, release/*"));
        let pat_sub = cx.subscribe_in(&patterns, window, |this, _, e: &InputEvent, _window, cx| {
            match e {
                // Enter applies the rules and turns the filter on.
                InputEvent::PressEnter { .. } => {
                    this.commit_patterns(true, cx);
                    cx.emit(ToolbarEvent::Done);
                }
                InputEvent::Blur => this.commit_patterns(false, cx),
                _ => {}
            }
        });
        let settings_sub = cx.observe_global_in::<Settings>(window, |this, window, cx| {
            this.sync_patterns(window, cx);
            cx.notify();
        });
        Self {
            model: None,
            branches,
            offered: Vec::new(),
            patterns,
            _subs: vec![sub, pat_sub, settings_sub],
        }
    }

    fn root(&self, cx: &App) -> Option<std::path::PathBuf> {
        self.model.as_ref().map(|m| m.read(cx).root())
    }

    /// Store the typed rules for the active repository (`enable`: also turn
    /// the filter on).
    fn commit_patterns(&mut self, enable: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let rules = self.patterns.read(cx).value().trim().to_string();
        let current = Settings::get(cx).branch_pattern(&root);
        if current.rules == rules && (!enable || current.enabled) {
            return;
        }
        Settings::update(cx, |s| {
            s.update_branch_pattern(&root, |p| {
                p.rules = rules;
                if enable {
                    p.enabled = true;
                }
            })
        });
        cx.notify();
    }

    /// Turn the active repository's pattern filter on or off.
    pub fn toggle_patterns(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let rules = self.patterns.read(cx).value().trim().to_string();
        Settings::update(cx, |s| {
            s.update_branch_pattern(&root, |p| {
                p.rules = rules;
                p.enabled = !p.enabled;
            })
        });
        cx.notify();
    }

    /// Switch between showing only matching branches and hiding them; also
    /// turns the filter on.
    pub fn toggle_pattern_mode(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let exclude = !Settings::get(cx).branch_pattern(&root).exclude;
        self.set_pattern_mode(exclude, cx);
    }

    fn set_pattern_mode(&mut self, exclude: bool, cx: &mut Context<Self>) {
        let Some(root) = self.root(cx) else { return };
        let rules = self.patterns.read(cx).value().trim().to_string();
        Settings::update(cx, |s| {
            s.update_branch_pattern(&root, |p| {
                p.rules = rules;
                p.exclude = exclude;
                p.enabled = true;
            })
        });
        cx.notify();
    }

    pub fn focus_patterns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.patterns.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Show the active repository's rules unless they are being edited.
    fn sync_patterns(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rules = self
            .root(cx)
            .map(|r| Settings::get(cx).branch_pattern(&r).rules)
            .unwrap_or_default();
        let input = self.patterns.clone();
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        if !focused && input.read(cx).value().as_ref() != rules {
            input.update(cx, |i, cx| i.set_value(rules, window, cx));
        }
    }

    pub fn set_model(
        &mut self,
        model: Option<Entity<RepoModel>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.model != model {
            if self.model.is_some() {
                // Keep rules typed but not yet applied in the repository left.
                self.commit_patterns(false, cx);
            }
            self.model = model;
            self.offered.clear();
            self.model_changed(window, cx);
        }
    }

    /// Re-sync the branch list / selection with the model's snapshot.
    pub fn model_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_patterns(window, cx);
        let (locals, remotes, selected) = match &self.model {
            Some(model) => {
                let m = model.read(cx);
                let mut locals: Vec<SharedString> = Vec::new();
                let mut remotes: Vec<SharedString> = Vec::new();
                if let Some(s) = &m.snapshot {
                    let head = s.head.branch_name().map(str::to_string);
                    for r in &s.refs {
                        match r.kind {
                            RefKind::LocalBranch => locals.push(r.name.clone().into()),
                            RefKind::RemoteBranch { .. } if !r.name.ends_with("/HEAD") => {
                                remotes.push(r.name.clone().into())
                            }
                            _ => {}
                        }
                    }
                    locals.sort();
                    if let Some(head) = head
                        && let Some(ix) = locals.iter().position(|b| b.as_ref() == head)
                    {
                        let b = locals.remove(ix);
                        locals.insert(0, b);
                    }
                    remotes.sort();
                }
                let selected: Vec<SharedString> = match &m.log_options.branches {
                    BranchFilter::All => Vec::new(),
                    BranchFilter::Selected(v) => v.iter().map(|s| s.clone().into()).collect(),
                };
                (locals, remotes, selected)
            }
            None => (Vec::new(), Vec::new(), Vec::new()),
        };
        let offered: Vec<SharedString> = locals.iter().chain(&remotes).cloned().collect();
        let current: Vec<SharedString> = self.branches.read(cx).selected_values();
        if offered != self.offered {
            self.offered = offered;
            let mut groups = Vec::new();
            if !locals.is_empty() {
                groups.push(SearchableGroup::new("Local").items(locals));
            }
            if !remotes.is_empty() {
                groups.push(SearchableGroup::new("Remote").items(remotes));
            }
            self.branches.update(cx, |state, cx| {
                state.set_items(BranchList::new(groups), window, cx);
                state.set_selected_values(&selected, window, cx);
            });
        } else if current != selected {
            self.branches.update(cx, |state, cx| {
                state.set_selected_values(&selected, window, cx);
            });
        }
        cx.notify();
    }

    fn apply_filter(&mut self, values: Vec<SharedString>, cx: &mut Context<Self>) {
        let filter = if values.is_empty() {
            BranchFilter::All
        } else {
            BranchFilter::Selected(values.iter().map(|v| v.to_string()).collect())
        };
        if let Some(model) = &self.model {
            model.update(cx, |m, cx| m.set_branch_filter(filter, cx));
        }
        cx.notify();
    }

    pub fn focus_branch_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.branches
            .clone()
            .update(cx, |s, cx| s.focus(window, cx));
    }
}

impl Render for Toolbar {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let show_remotes = Settings::get(cx).graph.show_remote_branches;
        let (loading, fetching, fetch_frac, has_remotes, filter_count) = match &self.model {
            Some(m) => {
                let m = m.read(cx);
                let frac = match &m.fetch {
                    FetchState::Fetching(Some(p)) => p.fraction,
                    _ => None,
                };
                let count = match &m.log_options.branches {
                    BranchFilter::All => 0,
                    BranchFilter::Selected(v) => v.len(),
                };
                (
                    m.is_loading(),
                    m.is_fetching(),
                    frac,
                    m.snapshot.as_ref().is_none_or(|s| !s.remotes.is_empty()),
                    count,
                )
            }
            None => (false, false, None, false, 0),
        };
        let enabled = self.model.is_some();

        let label = |text: &'static str| {
            div()
                .text_xs()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.muted_foreground)
                .child(text)
        };

        let filter_tip = keymap::with_shortcut("Show only these branches", &FocusBranchFilter, cx);
        let branch_filter = div()
            .id("branch-filter")
            .w(px(260.))
            .child(
                Combobox::new(&self.branches)
                    .small()
                    .icon(icon(Lucide::GitBranch))
                    .placeholder("Show All")
                    .search_placeholder("Filter branches…")
                    .cleanable(true)
                    .menu_width(px(320.))
                    .disabled(!enabled),
            )
            .tooltip(move |w, cx| Tooltip::new(filter_tip.clone()).build(w, cx));

        let (pat_on, exclude, pinned) = match self.model.as_ref().map(|m| m.read(cx).root()) {
            Some(root) => {
                let s = Settings::get(cx);
                let p = s.branch_pattern(&root);
                (p.enabled, p.exclude, s.pinned_branches_for(&root))
            }
            None => (false, false, Vec::new()),
        };
        let pinned_text = if pinned.is_empty() {
            "the checked-out branch".to_string()
        } else {
            format!("{} and the checked-out branch", pinned.join(", "))
        };
        let pat_tip: SharedString = format!(
            "{}\nComma-separated rules: * matches anything, !rule makes an exception.\nAlways shown: {pinned_text}.",
            keymap::with_shortcut("Branch pattern filter", &ToggleBranchPatterns, cx)
        )
        .into();
        let pat_tip2 = pat_tip.clone();
        let pattern_toggle = div()
            .id("pattern-toggle")
            .child(
                Switch::new("branch-patterns")
                    .small()
                    .checked(pat_on)
                    .label("Patterns")
                    .disabled(!enabled)
                    .on_click(cx.listener(|this, _: &bool, _, cx| this.toggle_patterns(cx))),
            )
            .tooltip(move |w, cx| Tooltip::new(pat_tip.clone()).build(w, cx));
        let mode_tip = keymap::with_shortcut(
            "Only: show just the matching branches · Hide: show all but the matching ones",
            &ToggleBranchPatternMode,
            cx,
        );
        // The active mode filled with the accent colour, the other one plain.
        let mode_button = |id: &'static str, text: &'static str, active: bool| {
            let b = Button::new(id).label(text).selected(active);
            if active { b.primary() } else { b.outline() }
        };
        let pattern_mode = div()
            .id("pattern-mode")
            .when(!pat_on, |d| d.opacity(0.55))
            .child(
                ButtonGroup::new("pattern-mode-group")
                    .xsmall()
                    .disabled(!enabled)
                    .child(mode_button("pattern-only", "Only", !exclude))
                    .child(mode_button("pattern-hide", "Hide", exclude))
                    .on_click(cx.listener(|this, clicks: &Vec<usize>, _, cx| {
                        this.set_pattern_mode(clicks.contains(&1), cx)
                    })),
            )
            .tooltip(move |w, cx| Tooltip::new(mode_tip.clone()).build(w, cx));
        let pattern_input = div()
            .id("pattern-input")
            .w(px(240.))
            .when(!pat_on, |d| d.opacity(0.55))
            .child(
                Input::new(&self.patterns)
                    .small()
                    .prefix(icon(Lucide::Asterisk).small().text_color(if pat_on {
                        t.primary
                    } else {
                        t.muted_foreground
                    }))
                    .disabled(!enabled),
            )
            .tooltip(move |w, cx| {
                Tooltip::new(format!(
                    "{}\n{}",
                    pat_tip2,
                    keymap::with_shortcut("Edit patterns", &FocusBranchPatterns, cx)
                ))
                .build(w, cx)
            });

        let remote_tip = keymap::with_shortcut("Show remote branches", &ToggleRemoteBranches, cx);
        let remote_toggle = div()
            .id("remote-toggle")
            .child(
                Switch::new("show-remotes")
                    .small()
                    .checked(show_remotes)
                    .label("Remote branches")
                    .on_click(|checked, _, cx| {
                        let checked = *checked;
                        Settings::update(cx, |s| s.graph.show_remote_branches = checked);
                    }),
            )
            .tooltip(move |w, cx| Tooltip::new(remote_tip.clone()).build(w, cx));

        let fetch_tip = if fetching {
            match fetch_frac {
                Some(f) => format!("Fetching… {:.0}%", f * 100.).into(),
                None => "Fetching…".into(),
            }
        } else {
            keymap::with_shortcut("Fetch from remotes", &Fetch, cx)
        };
        let fetch_btn = Button::new("tb-fetch")
            .ghost()
            .small()
            .when(!fetching, |b| b.icon(icon(Lucide::CloudDownload)))
            .when(fetching, |b| {
                b.child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(spinner())
                        .children(fetch_frac.map(|f| {
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(format!("{:.0}%", f * 100.))
                        })),
                )
            })
            .disabled(!enabled || !has_remotes || fetching)
            .tooltip(fetch_tip)
            .on_click(|_, w, cx| w.dispatch_action(Box::new(Fetch), cx));

        let refresh_btn = Button::new("tb-refresh")
            .ghost()
            .small()
            .icon(icon(Lucide::RefreshCw))
            .loading(loading)
            .disabled(!enabled)
            .tooltip(if loading {
                "Refreshing…".into()
            } else {
                keymap::with_shortcut("Refresh", &Refresh, cx)
            })
            .on_click(|_, w, cx| w.dispatch_action(Box::new(Refresh), cx));

        let board = Settings::get(cx).appearance.main_view == crate::settings::MainView::Board;
        let view_tip = keymap::with_shortcut(
            "Board: where each branch stands · Graph: every commit",
            &ToggleBoardView,
            cx,
        );
        let view_btn = |id: &'static str, ic: Lucide, text: &'static str, active: bool| {
            let b = Button::new(id).icon(icon(ic)).label(text).selected(active);
            if active { b.primary() } else { b.outline() }
        };
        let view_toggle = div()
            .id("view-toggle")
            .child(
                ButtonGroup::new("view-toggle-group")
                    .xsmall()
                    .disabled(!enabled)
                    .child(view_btn("view-board", Lucide::SquareKanban, "Board", board))
                    .child(view_btn("view-graph", Lucide::GitGraph, "Graph", !board))
                    .on_click(cx.listener(move |_, clicks: &Vec<usize>, w, cx| {
                        let want_board = clicks.contains(&0);
                        if want_board != board {
                            w.dispatch_action(Box::new(ToggleBoardView), cx);
                        }
                    })),
            )
            .tooltip(move |w, cx| Tooltip::new(view_tip.clone()).build(w, cx));

        let find_btn = Button::new("tb-find")
            .ghost()
            .small()
            .icon(icon(Lucide::Search))
            .disabled(!enabled)
            .tooltip(keymap::with_shortcut("Find commits", &Find, cx))
            .on_click(|_, w, cx| w.dispatch_action(Box::new(Find), cx));

        let settings_btn = Button::new("tb-settings")
            .ghost()
            .small()
            .icon(icon(Lucide::SlidersHorizontal))
            .tooltip(keymap::with_shortcut("Settings", &OpenSettings, cx))
            .on_click(|_, w, cx| w.dispatch_action(Box::new(OpenSettings), cx));

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .h(px(40.))
            .px_3()
            .flex_shrink_0()
            .border_b_1()
            .border_color(t.border)
            .bg(t.background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    // Sidebar hidden: its toggle sits here (else in the sidebar).
                    .when(!Settings::get(cx).appearance.sidebar_visible, |d| {
                        d.child(
                            Button::new("tb-show-sidebar")
                                .ghost()
                                .small()
                                .icon(icon(Lucide::PanelLeftOpen))
                                .tooltip(keymap::with_shortcut("Show sidebar", &ToggleSidebar, cx))
                                .on_click(|_, w, cx| {
                                    w.dispatch_action(Box::new(ToggleSidebar), cx)
                                }),
                        )
                    })
                    .child(view_toggle)
                    .child(div().w(px(1.)).h(px(18.)).bg(t.border))
                    .when(!board, |d| d.child(label("Branches")).child(branch_filter))
                    .when(!board && filter_count > 0, |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(t.muted_foreground)
                                .child(format!("{filter_count} selected")),
                        )
                    })
                    .child(div().w(px(1.)).h(px(18.)).bg(t.border))
                    .child(pattern_toggle)
                    .child(pattern_mode)
                    .child(pattern_input)
                    .when(!board, |d| {
                        d.child(div().w(px(1.)).h(px(18.)).bg(t.border))
                            .child(remote_toggle)
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_0p5()
                    .when(!board, |d| d.child(find_btn))
                    .child(fetch_btn)
                    .child(refresh_btn)
                    .child(div().w(px(1.)).h(px(18.)).mx_1().bg(t.border))
                    .child(settings_btn),
            )
    }
}
