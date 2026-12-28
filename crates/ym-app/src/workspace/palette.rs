//! Command palette: fuzzy list of every command (with its shortcut) plus
//! "Switch to <repo>" entries. Rendered as an overlay by the workspace, which
//! runs the chosen command after focusing the graph.

use gpui_kit::component::command::{Command, CommandItem, CommandState};
use gpui_kit::component::{ActiveTheme, IndexPath, Sizable};
use gpui_kit::*;

use super::util::{Lucide, fuzzy_score, icon};
use crate::actions::SwitchToRepo;
use crate::settings::keymap::{self, CommandDef};

pub enum PaletteEvent {
    Dismiss,
    SwitchRepo(usize),
    Run(Box<dyn Action>),
}

enum Entry {
    Repo {
        index: usize,
        name: SharedString,
        path: SharedString,
    },
    Command(CommandDef),
}

impl Entry {
    fn text(&self) -> String {
        match self {
            Entry::Repo { name, .. } => format!("Switch to Repository: {name}"),
            Entry::Command(c) => format!("{}: {}", c.category, c.label),
        }
    }
}

pub struct Palette {
    state: Entity<CommandState>,
    entries: Vec<Entry>,
    /// Indices into `entries` matching the query, best first.
    matched: Vec<usize>,
}

impl EventEmitter<PaletteEvent> for Palette {}

impl Palette {
    pub fn new(
        repos: Vec<(usize, SharedString, SharedString)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let state = cx.new(|cx| CommandState::new(window, cx));
        let mut entries: Vec<Entry> = keymap::commands()
            .into_iter()
            .filter(|c| c.palette)
            .map(Entry::Command)
            .collect();
        entries.extend(repos.into_iter().map(|(index, name, path)| Entry::Repo {
            index,
            name,
            path,
        }));
        let matched = (0..entries.len()).collect();
        Self {
            state,
            entries,
            matched,
        }
    }

    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.state.clone().update(cx, |s, cx| s.focus(window, cx));
    }

    fn set_query(&mut self, query: &str, cx: &mut Context<Self>) {
        let mut scored: Vec<(i32, usize)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let label = match e {
                    Entry::Repo { name, .. } => name.to_string(),
                    Entry::Command(c) => c.label.to_string(),
                };
                // Match the label first; fall back to "category: label".
                fuzzy_score(query, &label)
                    .map(|s| s + 20)
                    .or_else(|| fuzzy_score(query, &e.text()))
                    .map(|s| (s, i))
            })
            .collect();
        if !query.trim().is_empty() {
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        }
        self.matched = scored.into_iter().map(|(_, i)| i).collect();
        cx.notify();
    }

    fn confirm(&mut self, row: usize, cx: &mut Context<Self>) {
        let Some(entry) = self.matched.get(row).and_then(|i| self.entries.get(*i)) else {
            return;
        };
        let event = match entry {
            Entry::Repo { index, .. } => PaletteEvent::SwitchRepo(*index),
            Entry::Command(c) => PaletteEvent::Run(c.action()),
        };
        cx.emit(event);
    }

    fn item(&self, ix: usize, cx: &App) -> CommandItem {
        match &self.entries[ix] {
            Entry::Repo { index, name, path } => {
                let kbd = (*index < 9)
                    .then(|| keymap::kbd_for(&SwitchToRepo { index: *index }, cx))
                    .flatten();
                let (name, path) = (name.clone(), path.clone());
                CommandItem::new()
                    .label(format!("Switch to {name}"))
                    .child(move |_, cx| {
                        let t = cx.theme();
                        row(
                            icon(Lucide::FolderGit2),
                            div()
                                .flex()
                                .items_baseline()
                                .gap_2()
                                .min_w_0()
                                .child(div().text_color(t.muted_foreground).child("Switch to"))
                                .child(name.clone())
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(t.muted_foreground)
                                        .truncate()
                                        .child(path.clone()),
                                ),
                            kbd.clone(),
                        )
                    })
            }
            Entry::Command(c) => {
                let kbd = keymap::kbd_for(c.action().as_ref(), cx);
                let (category, label) = (c.category, c.label.clone());
                CommandItem::new().label(label.clone()).child(move |_, cx| {
                    let t = cx.theme();
                    row(
                        icon(category_icon(category)),
                        div()
                            .flex()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(t.muted_foreground)
                                    .child(format!("{category}:")),
                            )
                            .child(label.clone()),
                        kbd.clone(),
                    )
                })
            }
        }
    }
}

fn row(
    lead: gpui_kit::component::Icon,
    content: Div,
    kbd: Option<gpui_kit::component::kbd::Kbd>,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .w_full()
        .child(lead.size(px(14.)))
        .child(content.flex_1())
        .children(kbd)
}

fn category_icon(category: &str) -> Lucide {
    match category {
        "Application" => Lucide::AppWindow,
        "Repositories" => Lucide::FolderGit2,
        "Repository" => Lucide::GitFork,
        "View" => Lucide::Eye,
        "Navigation" => Lucide::Navigation,
        "Commit" => Lucide::GitCommitHorizontal,
        "Find" => Lucide::Search,
        "Details" => Lucide::FileDiff,
        "Git" => Lucide::GitMerge,
        _ => Lucide::Command,
    }
}

impl Render for Palette {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let items: Vec<CommandItem> = self.matched.iter().map(|i| self.item(*i, cx)).collect();
        let weak = cx.entity().downgrade();
        let weak_q = weak.clone();
        let weak_c = weak.clone();
        Command::new(&self.state)
            .large()
            .filterable(false)
            .placeholder("Type a command or repository name…")
            .max_h(px(420.))
            .items(items)
            .on_query(move |q, _, cx| {
                let q = q.to_string();
                weak_q.update(cx, |this, cx| this.set_query(&q, cx)).ok();
            })
            .on_confirm(move |ix: IndexPath, _, cx| {
                weak_c.update(cx, |this, cx| this.confirm(ix.row, cx)).ok();
            })
            .on_cancel(move |_, cx| {
                weak.update(cx, |_, cx| cx.emit(PaletteEvent::Dismiss)).ok();
            })
            .empty(|_, _, cx| {
                div()
                    .p_4()
                    .text_sm()
                    .text_color(cx.theme().muted_foreground)
                    .child("No matching commands")
            })
    }
}

/// The palette as a modal overlay (backdrop + centered card).
pub fn overlay(palette: Entity<Palette>, cx: &mut Context<super::Workspace>) -> AnyElement {
    let t = cx.theme().clone();
    deferred(
        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .bg(t.overlay)
            .flex()
            .flex_col()
            .items_center()
            .pt(px(72.))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| this.close_palette(window, cx)),
            )
            .child(
                div()
                    .id("palette-card")
                    .w(px(620.))
                    .max_w(relative(0.9))
                    .rounded(t.radius_lg)
                    .border_1()
                    .border_color(t.border)
                    .bg(t.popover)
                    .shadow_xl()
                    .overflow_hidden()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(palette),
            ),
    )
    .with_priority(1)
    .into_any_element()
}
