//! Full-window settings page. Every change applies live and is persisted via
//! `Settings::update`.

use gpui_kit::component::button::{Button, ButtonVariants};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::kbd::Kbd;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme, Sizable};
use gpui_kit::component::{Disableable as _, WindowExt as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use ym_core::CommitOrder;

use super::util::{Lucide, icon};
use crate::settings::graph::{DateFormat, EdgeStyle, GraphSettings};
use crate::settings::keymap::{self, KeybindingOverride};
use crate::settings::{RepoEntry, Settings, ThemeMode};

pub struct CloseSettings;

/// Dragged when reordering the pinned branch list.
#[derive(Clone)]
struct PinDrag(usize, String);

impl Render for PinDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme();
        div()
            .px_2()
            .py_1()
            .rounded(t.radius)
            .bg(t.secondary)
            .border_1()
            .border_color(t.border)
            .text_sm()
            .child(self.1.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Repositories,
    Fetching,
    Graph,
    Board,
    GitActions,
    Keyboard,
}

const SECTIONS: [(Section, &str, Lucide); 7] = [
    (Section::General, "Appearance", Lucide::Palette),
    (Section::Repositories, "Repositories", Lucide::FolderGit2),
    (Section::Fetching, "Fetching", Lucide::CloudDownload),
    (Section::Graph, "Graph", Lucide::GitGraph),
    (Section::Board, "Branch Board", Lucide::SquareKanban),
    (Section::GitActions, "Git Actions", Lucide::GitMerge),
    (Section::Keyboard, "Keyboard", Lucide::Keyboard),
];

pub struct SettingsPage {
    focus: FocusHandle,
    section: Section,
    /// Hex inputs for the lane colours (rebuilt when the count changes).
    color_inputs: Vec<Entity<InputState>>,
    /// "Add branch" input of the branch order list.
    pin_input: Entity<InputState>,
    /// Repository whose own settings the Repositories section shows.
    repo_sel: usize,
    /// Command id currently recording a keystroke.
    recording: Option<String>,
    _record_sub: Option<Subscription>,
    _subs: Vec<Subscription>,
}

impl EventEmitter<CloseSettings> for SettingsPage {}

impl SettingsPage {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let pin_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Branch name, e.g. release"));
        let pin_sub = cx.subscribe_in(&pin_input, window, |this, _, e: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = e {
                this.add_pinned(window, cx);
            }
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            section: Section::General,
            color_inputs: Vec::new(),
            pin_input,
            repo_sel: Settings::get(cx).active_repository,
            recording: None,
            _record_sub: None,
            _subs: Vec::new(),
        };
        this.rebuild_color_inputs(window, cx);
        this._subs.push(pin_sub);
        this._subs.push(
            cx.observe_global_in::<Settings>(window, |this, window, cx| {
                let colors = &Settings::get(cx).graph.colors;
                if colors.len() != this.color_inputs.len() {
                    this.rebuild_color_inputs(window, cx);
                } else {
                    // Sync values changed elsewhere (e.g. reset) unless being edited.
                    let colors = colors.clone();
                    for (input, color) in this.color_inputs.clone().iter().zip(colors) {
                        let focused = input.read(cx).focus_handle(cx).is_focused(window);
                        if !focused && input.read(cx).value().as_ref() != color {
                            input.update(cx, |i, cx| i.set_value(color, window, cx));
                        }
                    }
                }
                cx.notify();
            }),
        );
        this
    }

    fn rebuild_color_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let colors = Settings::get(cx).graph.colors.clone();
        self.color_inputs = colors
            .iter()
            .enumerate()
            .map(|(ix, c)| {
                let input = cx.new(|cx| InputState::new(window, cx).default_value(c.clone()));
                let sub =
                    cx.subscribe_in(&input, window, move |_, input, e: &InputEvent, _, cx| {
                        if let InputEvent::Change = e {
                            let v = input.read(cx).value().trim().to_string();
                            if parse_hex(&v).is_some() {
                                Settings::update(cx, |s| {
                                    if let Some(slot) = s.graph.colors.get_mut(ix) {
                                        *slot = v.clone();
                                    }
                                });
                            }
                        }
                    });
                self._subs.push(sub);
                input
            })
            .collect();
    }

    /// The repository the Repositories section shows (path, display name).
    fn selected_repo(&self, cx: &App) -> Option<(std::path::PathBuf, String)> {
        let s = Settings::get(cx);
        let e = s
            .repositories
            .get(self.repo_sel.min(s.repositories.len().saturating_sub(1)))?;
        let name = e
            .name
            .clone()
            .unwrap_or_else(|| super::default_name(&e.path));
        Some((e.path.clone(), name))
    }

    /// Append the names typed in the input to the selected repository's order.
    fn add_pinned(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let names = crate::graph_view::pins::parse_list(&self.pin_input.read(cx).value());
        let Some((root, _)) = self.selected_repo(cx) else {
            return;
        };
        if names.is_empty() {
            return;
        }
        edit_order(&root, cx, move |l| {
            for n in names {
                if !l.contains(&n) {
                    l.push(n);
                }
            }
        });
        self.pin_input
            .update(cx, |i, cx| i.set_value("", window, cx));
        cx.notify();
    }

    /// Settings → Repositories: the selected repository's branch order.
    fn render_pinned(&self, root: &std::path::Path, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let list = Settings::get(cx).pinned_branches_for(root);
        let is_default = Settings::get(cx).repo_pinned_branches(root).is_none();
        let len = list.len();
        let mut c = card(cx);
        if list.is_empty() {
            c = c.child(
                div()
                    .px_4()
                    .py_3()
                    .text_sm()
                    .text_color(t.muted_foreground)
                    .child("No long-lived branches: every branch is laid out automatically."),
            );
        }
        for (ix, name) in list.iter().enumerate() {
            c = c.child(
                div()
                    .id(SharedString::from(format!("pin-row-{ix}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_1p5()
                    .border_b_1()
                    .border_color(t.border.opacity(0.6))
                    .on_drag(PinDrag(ix, name.clone()), |d, _, _, cx| {
                        cx.new(|_| d.clone())
                    })
                    .drag_over::<PinDrag>(|s, _, _, cx| {
                        s.border_t_2().border_color(cx.theme().drag_border)
                    })
                    .on_drop({
                        let root = root.to_path_buf();
                        move |d: &PinDrag, _, cx| {
                            let from = d.0;
                            edit_order(&root, cx, move |l| {
                                if from < l.len() && ix < l.len() && from != ix {
                                    let v = l.remove(from);
                                    l.insert(ix, v);
                                }
                            })
                        }
                    })
                    .child(
                        icon(Lucide::GripVertical)
                            .size(px(14.))
                            .text_color(t.muted_foreground)
                            .cursor_grab(),
                    )
                    .child(
                        div()
                            .w(px(18.))
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(format!("{}.", ix + 1)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .font_family(t.mono_font_family.clone())
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new(SharedString::from(format!("pin-up-{ix}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon(Lucide::ArrowUp))
                                    .tooltip("Move up")
                                    .disabled(ix == 0)
                                    .on_click({
                                        let root = root.to_path_buf();
                                        move |_, _, cx| {
                                            edit_order(&root, cx, move |l| l.swap(ix, ix - 1))
                                        }
                                    }),
                            )
                            .child(
                                Button::new(SharedString::from(format!("pin-down-{ix}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon(Lucide::ArrowDown))
                                    .tooltip("Move down")
                                    .disabled(ix + 1 >= len)
                                    .on_click({
                                        let root = root.to_path_buf();
                                        move |_, _, cx| {
                                            edit_order(&root, cx, move |l| l.swap(ix, ix + 1))
                                        }
                                    }),
                            )
                            .child(
                                Button::new(SharedString::from(format!("pin-remove-{ix}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon(Lucide::X))
                                    .tooltip("Remove")
                                    .on_click({
                                        let root = root.to_path_buf();
                                        move |_, _, cx| {
                                            edit_order(&root, cx, move |l| {
                                                if ix < l.len() {
                                                    l.remove(ix);
                                                }
                                            })
                                        }
                                    }),
                            ),
                    ),
            );
        }
        c = c.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .py_3()
                .child(
                    div()
                        .w(px(220.))
                        .child(Input::new(&self.pin_input).xsmall()),
                )
                .child(
                    Button::new("pin-add")
                        .outline()
                        .xsmall()
                        .icon(icon(Lucide::Plus))
                        .label("Add")
                        .on_click(cx.listener(|this, _, w, cx| this.add_pinned(w, cx))),
                )
                .child(div().flex_1())
                .child(
                    Button::new("pin-clear")
                        .ghost()
                        .xsmall()
                        .label("None")
                        .tooltip("No long-lived branches in this repository")
                        .disabled(list.is_empty())
                        .on_click({
                            let root = root.to_path_buf();
                            move |_, _, cx| edit_order(&root, cx, |l| l.clear())
                        }),
                )
                .child(
                    Button::new("pin-reset")
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::RotateCcw))
                        .label("Default order")
                        .disabled(is_default)
                        .on_click({
                            let root = root.to_path_buf();
                            move |_, _, cx| {
                                Settings::update(cx, |s| s.set_repo_pinned_branches(&root, None))
                            }
                        }),
                ),
        );
        c
    }

    fn start_recording(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.recording = Some(id);
        self.focus.focus(window, cx);
        let weak = cx.entity().downgrade();
        self._record_sub = Some(cx.intercept_keystrokes(move |event, _window, cx| {
            let k = &event.keystroke;
            let modifier_only = matches!(
                k.key.as_str(),
                "shift" | "control" | "alt" | "platform" | "function" | "capslock" | ""
            );
            if modifier_only {
                return;
            }
            cx.stop_propagation();
            let cancel = k.key == "escape" && !k.modifiers.modified();
            let keys = keymap::keystroke_to_string(k);
            weak.update(cx, |this, cx| {
                if let Some(id) = this.recording.take()
                    && !cancel
                {
                    set_override(&id, Some(keys), cx);
                }
                this._record_sub = None;
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }
}

fn set_override(id: &str, keys: Option<String>, cx: &mut App) {
    let id = id.to_string();
    Settings::update(cx, |s| {
        s.keybindings.retain(|o| o.action != id);
        if let Some(keys) = keys {
            s.keybindings.push(KeybindingOverride {
                action: id,
                keystrokes: keys,
                context: None,
            });
        }
    });
}

pub fn parse_hex(s: &str) -> Option<Hsla> {
    let hex = s.strip_prefix('#')?;
    if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(hex, 16).ok()?;
    Some(rgb(v).into())
}

impl Focusable for SettingsPage {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

fn section_title(title: &str, subtitle: &str, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .mb_4()
        .child(
            div()
                .text_xl()
                .font_weight(FontWeight::SEMIBOLD)
                .child(title.to_string()),
        )
        .child(
            div()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child(subtitle.to_string()),
        )
}

fn group(title: &str, cx: &App) -> Div {
    let t = cx.theme();
    div().flex().flex_col().mb_5().child(
        div()
            .text_xs()
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(t.muted_foreground)
            .mb_2()
            .child(title.to_uppercase()),
    )
}

fn card(cx: &App) -> Div {
    let t = cx.theme();
    div()
        .flex()
        .flex_col()
        .rounded(t.radius_lg)
        .border_1()
        .border_color(t.border)
        .bg(t.group_box)
}

fn row(title: &str, description: &str, control: impl IntoElement, cx: &App) -> Div {
    let t = cx.theme();
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap_6()
        .px_4()
        .py_3()
        .border_b_1()
        .border_color(t.border.opacity(0.6))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_0p5()
                .min_w_0()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.to_string()),
                )
                .when(!description.is_empty(), |d| {
                    d.child(
                        div()
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(description.to_string()),
                    )
                }),
        )
        .child(div().flex_shrink_0().child(control))
}

fn toggle(
    id: &'static str,
    checked: bool,
    set: impl Fn(&mut Settings, bool) + 'static,
) -> impl IntoElement {
    Switch::new(id).checked(checked).on_click(move |v, _, cx| {
        let v = *v;
        Settings::update(cx, |s| set(s, v));
    })
}

fn segmented<T: Copy + PartialEq + 'static>(
    id: &'static str,
    current: T,
    options: &[(T, &'static str)],
    set: fn(&mut Settings, T),
    cx: &App,
) -> impl IntoElement {
    let t = cx.theme();
    div()
        .flex()
        .p(px(2.))
        .gap(px(2.))
        .rounded(t.radius)
        .bg(t.muted)
        .children(options.iter().enumerate().map(|(i, (value, label))| {
            let value = *value;
            let selected = value == current;
            div()
                .id(SharedString::from(format!("{id}-{i}")))
                .px_3()
                .py(px(3.))
                .rounded(t.radius - px(2.))
                .text_xs()
                .cursor_pointer()
                .when(selected, |d| {
                    d.bg(t.background)
                        .shadow_sm()
                        .text_color(t.foreground)
                        .font_weight(FontWeight::MEDIUM)
                })
                .when(!selected, |d| {
                    d.text_color(t.muted_foreground)
                        .hover(|s| s.text_color(t.foreground))
                })
                .child(label.to_string())
                .on_click(move |_, _, cx| Settings::update(cx, |s| set(s, value)))
        }))
}

/// Change the branch order of the repository at `root` (starting from the
/// order in effect, so the first edit turns the default into its own list).
fn edit_order(root: &std::path::Path, cx: &mut App, f: impl FnOnce(&mut Vec<String>)) {
    let root = root.to_path_buf();
    Settings::update(cx, move |s| {
        let mut l = s.pinned_branches_for(&root);
        f(&mut l);
        s.set_repo_pinned_branches(&root, Some(l));
    });
}

fn stepper(
    id: &'static str,
    value: f64,
    step: f64,
    min: f64,
    max: f64,
    suffix: &'static str,
    set: fn(&mut Settings, f64),
    cx: &App,
) -> impl IntoElement {
    let t = cx.theme();
    let shown = if value.fract() == 0.0 {
        format!("{value:.0}{suffix}")
    } else {
        format!("{value:.1}{suffix}")
    };
    div()
        .flex()
        .items_center()
        .gap_1()
        .child(
            Button::new(SharedString::from(format!("{id}-dec")))
                .xsmall()
                .outline()
                .icon(icon(Lucide::Minus))
                .disabled(value <= min)
                .on_click(move |_, _, cx| {
                    Settings::update(cx, |s| set(s, (value - step).max(min)))
                }),
        )
        .child(
            div()
                .min_w(px(64.))
                .text_center()
                .text_sm()
                .font_family(t.mono_font_family.clone())
                .child(shown),
        )
        .child(
            Button::new(SharedString::from(format!("{id}-inc")))
                .xsmall()
                .outline()
                .icon(icon(Lucide::Plus))
                .disabled(value >= max)
                .on_click(move |_, _, cx| {
                    Settings::update(cx, |s| set(s, (value + step).min(max)))
                }),
        )
}

// ---------------------------------------------------------------------------
// Sections
// ---------------------------------------------------------------------------

impl SettingsPage {
    fn render_general(&self, cx: &App) -> Div {
        let s = Settings::get(cx);
        let a = &s.appearance;
        div()
            .child(section_title(
                "Appearance",
                "Theme, text size, layout and updates.",
                cx,
            ))
            .child(
                group("Theme", cx).child(
                    card(cx)
                        .child(row(
                            "Color theme",
                            "Dark, light, or follow the operating system.",
                            segmented(
                                "theme",
                                a.theme,
                                &[
                                    (ThemeMode::Dark, "Dark"),
                                    (ThemeMode::Light, "Light"),
                                    (ThemeMode::System, "System"),
                                ],
                                |s, v| s.appearance.theme = v,
                                cx,
                            ),
                            cx,
                        ))
                        .child(row(
                            "Font size",
                            "Base size of the interface text.",
                            stepper(
                                "font-size",
                                a.ui_font_size as f64,
                                1.0,
                                10.0,
                                20.0,
                                " px",
                                |s, v| s.appearance.ui_font_size = v as f32,
                                cx,
                            ),
                            cx,
                        )),
                ),
            )
            .child(
                group("Updates", cx).child(
                    card(cx)
                        .child(row(
                            "Check for updates automatically",
                            "Once a day, on GitHub. Nothing about you or your repositories is sent.",
                            toggle("auto-update", s.updates.check_automatically, |s, v| {
                                s.updates.check_automatically = v
                            }),
                            cx,
                        ))
                        .child(row(
                            concat!("Yardmaster ", env!("CARGO_PKG_VERSION")),
                            "The version you are running.",
                            Button::new("check-updates")
                                .outline()
                                .xsmall()
                                .label("Check now")
                                .on_click(|_, w, cx| {
                                    w.dispatch_action(Box::new(crate::actions::CheckForUpdates), cx)
                                }),
                            cx,
                        )),
                ),
            )
            .child(
                group("Layout", cx).child(
                    card(cx)
                        .child(row(
                            "Show sidebar",
                            "Repository list on the left.",
                            toggle("sidebar-visible", a.sidebar_visible, |s, v| {
                                s.appearance.sidebar_visible = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Sidebar width",
                            "Drag the sidebar edge to resize it, too.",
                            stepper(
                                "sidebar-width",
                                a.sidebar_width as f64,
                                20.0,
                                180.0,
                                520.0,
                                " px",
                                |s, v| s.appearance.sidebar_width = v as f32,
                                cx,
                            ),
                            cx,
                        )),
                ),
            )
    }

    fn render_repositories(&self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let repos: Vec<RepoEntry> = Settings::get(cx).repositories.clone();
        let len = repos.len();
        let mut list = card(cx);
        if repos.is_empty() {
            list = list.child(
                div()
                    .p_4()
                    .text_sm()
                    .text_color(t.muted_foreground)
                    .child("No repositories yet."),
            );
        }
        let sel = self.repo_sel.min(len.saturating_sub(1));
        for (ix, e) in repos.iter().enumerate() {
            let name = e
                .name
                .clone()
                .unwrap_or_else(|| super::default_name(&e.path));
            let exists = e.path.is_dir();
            list = list.child(
                div()
                    .id(SharedString::from(format!("repo-row-{ix}")))
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_2()
                    .border_b_1()
                    .border_color(t.border.opacity(0.6))
                    .cursor_pointer()
                    .when(ix == sel, |d| d.bg(t.accent.opacity(0.5)))
                    .hover(|d| d.bg(t.accent.opacity(0.3)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo_sel = ix;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(22.))
                            .text_xs()
                            .text_color(t.muted_foreground)
                            .child(if ix < 9 {
                                format!("{}", ix + 1)
                            } else {
                                String::new()
                            }),
                    )
                    .child(
                        icon(if exists {
                            Lucide::FolderGit2
                        } else {
                            Lucide::FolderX
                        })
                        .size(px(15.))
                        .text_color(if exists {
                            t.muted_foreground
                        } else {
                            t.danger
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(name)
                                    .when(e.name.is_some(), |d| {
                                        d.child(
                                            div()
                                                .text_xs()
                                                .text_color(t.muted_foreground)
                                                .child("custom name"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(if exists { t.muted_foreground } else { t.danger })
                                    .truncate()
                                    .child(e.path.display().to_string()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new(SharedString::from(format!("repo-up-{ix}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon(Lucide::ArrowUp))
                                    .tooltip("Move up")
                                    .disabled(ix == 0)
                                    .on_click(move |_, _, cx| {
                                        Settings::update(cx, |s| s.repositories.swap(ix, ix - 1))
                                    }),
                            )
                            .child(
                                Button::new(SharedString::from(format!("repo-down-{ix}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon(Lucide::ArrowDown))
                                    .tooltip("Move down")
                                    .disabled(ix + 1 >= len)
                                    .on_click(move |_, _, cx| {
                                        Settings::update(cx, |s| s.repositories.swap(ix, ix + 1))
                                    }),
                            )
                            .when(e.name.is_some(), |d| {
                                d.child(
                                    Button::new(SharedString::from(format!("repo-unname-{ix}")))
                                        .ghost()
                                        .xsmall()
                                        .icon(icon(Lucide::RotateCcw))
                                        .tooltip("Reset name")
                                        .on_click(move |_, _, cx| {
                                            Settings::update(cx, |s| {
                                                if let Some(e) = s.repositories.get_mut(ix) {
                                                    e.name = None;
                                                }
                                            })
                                        }),
                                )
                            })
                            .child(
                                Button::new(SharedString::from(format!("repo-remove-{ix}")))
                                    .ghost()
                                    .xsmall()
                                    .icon(icon(Lucide::Trash))
                                    .tooltip("Remove from list")
                                    .on_click(move |_, _, cx| {
                                        Settings::update(cx, |s| {
                                            if ix < s.repositories.len() {
                                                s.repositories.remove(ix);
                                            }
                                        })
                                    }),
                            ),
                    ),
            );
        }
        let repo_settings = self.render_repo_settings(cx);
        div()
            .child(section_title(
                "Repositories",
                "Order defines the Cmd/Ctrl+1…9 shortcuts. Rename a repository by double-clicking it in the sidebar. \
                 Select a repository to edit its own settings below.",
                cx,
            ))
            .child(group("Open repositories", cx).child(list))
            .children(repo_settings)
            .child(
                Button::new("settings-add-repo")
                    .outline()
                    .small()
                    .icon(icon(Lucide::FolderPlus))
                    .label("Add Repository…")
                    .on_click(|_, w, cx| {
                        w.dispatch_action(Box::new(crate::actions::AddRepository), cx)
                    }),
            )
    }

    /// The selected repository's own settings: default branch, branch
    /// filter and branch order.
    fn render_repo_settings(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (root, name) = self.selected_repo(cx)?;
        let t = cx.theme().clone();
        let r = Settings::get(cx).repo(&root);
        let default_text = match &r.default_branch {
            Some(b) => b.clone(),
            None => "detected automatically".to_string(),
        };
        let f = r.branch_filter.clone();
        let (root2, name2) = (root.clone(), name.clone());
        let default_control = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .font_family(t.mono_font_family.clone())
                    .text_color(if r.default_branch.is_some() {
                        t.foreground
                    } else {
                        t.muted_foreground
                    })
                    .child(default_text),
            )
            .child(
                Button::new("repo-default-branch")
                    .outline()
                    .xsmall()
                    .label("Change…")
                    .on_click(move |_, w, cx| {
                        crate::git_actions::multi::set_default_branch_dialog(
                            root2.clone(),
                            name2.clone(),
                            w,
                            cx,
                        )
                    }),
            );
        let fr = root.clone();
        let filter_control = div()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .max_w(px(260.))
                    .truncate()
                    .text_sm()
                    .font_family(t.mono_font_family.clone())
                    .text_color(t.muted_foreground)
                    .child(if f.rules.trim().is_empty() {
                        "no rules".to_string()
                    } else {
                        format!("{} {}", if f.exclude { "hide" } else { "only" }, f.rules)
                    }),
            )
            .child(
                Switch::new("repo-filter-on")
                    .small()
                    .checked(f.enabled)
                    .on_click(move |v, _, cx| {
                        let v = *v;
                        let root = fr.clone();
                        Settings::update(cx, move |s| {
                            s.update_branch_pattern(&root, |p| p.enabled = v)
                        })
                    }),
            );
        let order = self.render_pinned(&root, cx);
        Some(
            div()
                .child(
                    group(&format!("{name}: settings"), cx).child(
                        card(cx)
                            .child(row(
                                "Default branch",
                                "The base the board compares with and \"check out default branches\" returns to.",
                                default_control,
                                cx,
                            ))
                            .child(row(
                                "Branch filter",
                                "Only / hide branches by pattern; edit the rules in the toolbar (Patterns).",
                                filter_control,
                                cx,
                            )),
                    ),
                )
                .child(group("Branch order", cx).child(order))
                .child(
                    div()
                        .mt(px(-12.))
                        .mb_5()
                        .text_xs()
                        .text_color(t.muted_foreground)
                        .child(
                            "Long-lived branches in promotion order, production first (drag or use the arrows): \
                             fixed lanes at the left of the graph, the top row of the board, and what \"Merge into …\" \
                             follows. Branches the repository doesn't have are skipped. Submodules have their own \
                             default branch and order: right-click them in the sidebar.",
                        ),
                ),
        )
    }

    fn render_fetching(&self, cx: &App) -> Div {
        let f = &Settings::get(cx).fetch;
        div()
            .child(section_title(
                "Fetching",
                "Keep remote branches up to date in the background.",
                cx,
            ))
            .child(
                group("Automatic", cx).child(
                    card(cx)
                        .child(row(
                            "Auto-fetch",
                            "Periodically fetch all open repositories.",
                            toggle("auto-fetch", f.auto_fetch, |s, v| s.fetch.auto_fetch = v),
                            cx,
                        ))
                        .child(row(
                            "Interval",
                            "Minutes between automatic fetches.",
                            stepper(
                                "fetch-interval",
                                f.interval_minutes as f64,
                                1.0,
                                1.0,
                                240.0,
                                " min",
                                |s, v| s.fetch.interval_minutes = v as u32,
                                cx,
                            ),
                            cx,
                        ))
                        .child(row(
                            "Fetch when opening",
                            "Fetch a repository right after it is opened.",
                            toggle("fetch-on-open", f.fetch_on_open, |s, v| {
                                s.fetch.fetch_on_open = v
                            }),
                            cx,
                        )),
                ),
            )
            .child(
                group("Pruning", cx).child(
                    card(cx)
                        .child(row(
                            "Prune",
                            "Remove remote-tracking branches that no longer exist (--prune).",
                            toggle("prune", f.prune, |s, v| s.fetch.prune = v),
                            cx,
                        ))
                        .child(row(
                            "Prune tags",
                            "Also remove local tags deleted on the remote (--prune-tags).",
                            toggle("prune-tags", f.prune_tags, |s, v| s.fetch.prune_tags = v),
                            cx,
                        )),
                ),
            )
    }

    fn render_board(&self, cx: &App) -> Div {
        let b = &Settings::get(cx).board;
        let board_on = Settings::get(cx).appearance.main_view == crate::settings::MainView::Board;
        div()
            .child(section_title(
                "Branch Board",
                "Where every branch stands, as cards: Active, In review, Stale and Merged. \
                 Switch between the graph and the board in the toolbar.",
                cx,
            ))
            .child(
                group("View", cx).child(
                    card(cx).child(row(
                        "Show the board",
                        "Use the branch board instead of the commit graph.",
                        toggle("board-on", board_on, |s, v| {
                            s.appearance.main_view = if v {
                                crate::settings::MainView::Board
                            } else {
                                crate::settings::MainView::Graph
                            }
                        }),
                        cx,
                    )),
                ),
            )
            .child(
                group("Columns", cx).child(
                    card(cx)
                        .child(row(
                            "Stale after",
                            "A branch without new commits for this long moves to Stale.",
                            stepper(
                                "board-stale",
                                b.stale_days as f64,
                                1.0,
                                1.0,
                                365.0,
                                " days",
                                |s, v| s.board.stale_days = v as u32,
                                cx,
                            ),
                            cx,
                        ))
                        .child(row(
                            "Merged column",
                            "Branches with nothing beyond the base, or whose pull request was merged.",
                            toggle("board-merged", b.show_merged, |s, v| s.board.show_merged = v),
                            cx,
                        ))
                        .child(row(
                            "Only my branches",
                            "By your git name / email, your GitHub login, or your first name as the branch prefix (alice/…).",
                            toggle("board-mine", b.only_mine, |s, v| s.board.only_mine = v),
                            cx,
                        )),
                ),
            )
            .child(
                group("Pull requests", cx).child(
                    card(cx).child(row(
                        "Load pull requests",
                        "State, checks and reviews from GitHub through the GitHub CLI (gh), with your own `gh auth login`. Reloaded after each fetch and every few minutes.",
                        toggle("board-prs", b.pull_requests, |s, v| s.board.pull_requests = v),
                        cx,
                    )),
                ),
            )
    }

    fn render_git_actions(&self, cx: &App) -> Div {
        use crate::settings::graph::ResetModeSetting;
        let d = &Settings::get(cx).graph.dialogs;
        div()
            .child(section_title(
                "Git Actions",
                "Initial choices in the action dialogs. Changing an option in a dialog also updates it here.",
                cx,
            ))
            .child(
                group("Merge", cx).child(
                    card(cx)
                        .child(row(
                            "Always create a merge commit",
                            "--no-ff, even when a fast-forward is possible.",
                            toggle("dlg-merge-no-ff", d.merge_no_ff, |s, v| s.graph.dialogs.merge_no_ff = v),
                            cx,
                        ))
                        .child(row(
                            "Squash commits",
                            "--squash: merge as a single new commit.",
                            toggle("dlg-merge-squash", d.merge_squash, |s, v| s.graph.dialogs.merge_squash = v),
                            cx,
                        ))
                        .child(row(
                            "Don't commit",
                            "--no-commit: stop before committing the merge.",
                            toggle("dlg-merge-no-commit", d.merge_no_commit, |s, v| {
                                s.graph.dialogs.merge_no_commit = v
                            }),
                            cx,
                        )),
                ),
            )
            .child(
                group("Branches", cx).child(
                    card(cx)
                        .child(row(
                            "Check out new branches",
                            "Create branch checks the new branch out.",
                            toggle("dlg-branch-checkout", d.create_branch_checkout, |s, v| {
                                s.graph.dialogs.create_branch_checkout = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Force delete",
                            "Delete branches even when they are not fully merged (-D).",
                            toggle("dlg-delete-force", d.delete_branch_force, |s, v| {
                                s.graph.dialogs.delete_branch_force = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Confirm commit checkout",
                            "Ask before checking out a commit (detached HEAD).",
                            toggle("dlg-confirm-detached", d.confirm_detached_checkout, |s, v| {
                                s.graph.dialogs.confirm_detached_checkout = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Reset mode",
                            "Mode preselected in the reset dialog.",
                            segmented(
                                "dlg-reset-mode",
                                d.reset_mode,
                                &[
                                    (ResetModeSetting::Soft, "Soft"),
                                    (ResetModeSetting::Mixed, "Mixed"),
                                    (ResetModeSetting::Hard, "Hard"),
                                ],
                                |s, v| s.graph.dialogs.reset_mode = v,
                                cx,
                            ),
                            cx,
                        )),
                ),
            )
            .child(
                group("Pull and checkout across repositories", cx).child(
                    card(cx)
                        .child(row(
                            "Pull: also pull submodules by default",
                            "Pull also pulls every submodule that is on a branch with an upstream (like “Pull incl. Submodules”).",
                            toggle("dlg-pull-subs", d.pull_submodules, |s, v| {
                                s.graph.dialogs.pull_submodules = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Checkout: also in submodules",
                            "Check out a branch of the same name in submodules that have it (recursively).",
                            toggle("dlg-checkout-subs", d.checkout_submodules, |s, v| {
                                s.graph.dialogs.checkout_submodules = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Checkout: also in other repositories",
                            "Check out a branch of the same name in the other repositories of the list.",
                            toggle("dlg-checkout-repos", d.checkout_other_repos, |s, v| {
                                s.graph.dialogs.checkout_other_repos = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Fall back to the default branch",
                            "When a submodule / repository doesn't have the branch, check out its default branch instead of skipping it.",
                            toggle("dlg-checkout-fallback", d.checkout_fallback_default, |s, v| {
                                s.graph.dialogs.checkout_fallback_default = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Create tracking branches",
                            "In submodules / other repositories, create the local branch from origin/<name> when only the remote branch exists.",
                            toggle("dlg-checkout-track", d.checkout_create_tracking, |s, v| {
                                s.graph.dialogs.checkout_create_tracking = v
                            }),
                            cx,
                        )),
                ),
            )
            .child(
                group("Push", cx).child(
                    card(cx)
                        .child(row(
                            "Set upstream",
                            "--set-upstream when pushing a branch.",
                            toggle("dlg-push-upstream", d.push_set_upstream, |s, v| {
                                s.graph.dialogs.push_set_upstream = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Force with lease",
                            "--force-with-lease when pushing a branch.",
                            toggle("dlg-push-lease", d.push_force_with_lease, |s, v| {
                                s.graph.dialogs.push_force_with_lease = v
                            }),
                            cx,
                        )),
                ),
            )
            .child(
                group("Tags, stashes and cherry-picks", cx).child(
                    card(cx)
                        .child(row(
                            "Push new tags",
                            "Push a tag to the default remote after creating it.",
                            toggle("dlg-tag-push", d.tag_push, |s, v| s.graph.dialogs.tag_push = v),
                            cx,
                        ))
                        .child(row(
                            "Delete tags on the remote",
                            "Also delete a tag on the remotes when deleting it.",
                            toggle("dlg-tag-delete-remote", d.delete_tag_on_remote, |s, v| {
                                s.graph.dialogs.delete_tag_on_remote = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Stash untracked files",
                            "Include untracked files when stashing.",
                            toggle("dlg-stash-untracked", d.stash_include_untracked, |s, v| {
                                s.graph.dialogs.stash_include_untracked = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Reinstate index",
                            "Restore staged changes when applying / popping a stash (--index).",
                            toggle("dlg-stash-index", d.stash_reinstate_index, |s, v| {
                                s.graph.dialogs.stash_reinstate_index = v
                            }),
                            cx,
                        ))
                        .child(row(
                            "Record cherry-pick origin",
                            "-x: note the original commit in the message.",
                            toggle("dlg-cp-x", d.cherry_pick_record_origin, |s, v| {
                                s.graph.dialogs.cherry_pick_record_origin = v
                            }),
                            cx,
                        )),
                ),
            )
    }

    fn render_graph(&self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let g: GraphSettings = Settings::get(cx).graph.clone();
        let bools: [(&'static str, &str, &str, bool, fn(&mut Settings, bool)); 16] = [
            (
                "g-remotes",
                "Show remote branches",
                "Remote-tracking branches and their commits.",
                g.show_remote_branches,
                |s, v| s.graph.show_remote_branches = v,
            ),
            (
                "g-tags",
                "Show tags",
                "Tag labels and commits only reachable from tags.",
                g.show_tags,
                |s, v| s.graph.show_tags = v,
            ),
            (
                "g-stashes",
                "Show stashes",
                "Stash entries as rows in the graph.",
                g.show_stashes,
                |s, v| s.graph.show_stashes = v,
            ),
            (
                "g-submodule-updates",
                "Show submodule pointer updates",
                "Badge commits that move a submodule to another commit.",
                g.show_submodule_updates,
                |s, v| s.graph.show_submodule_updates = v,
            ),
            (
                "g-uncommitted",
                "Show uncommitted changes",
                "A row for working tree changes at the top.",
                g.show_uncommitted_changes,
                |s, v| s.graph.show_uncommitted_changes = v,
            ),
            (
                "g-untracked",
                "Include untracked files",
                "Count untracked files as uncommitted changes.",
                g.show_untracked_files,
                |s, v| s.graph.show_untracked_files = v,
            ),
            (
                "g-first-parent",
                "First parent only",
                "Follow only the first parent of merge commits.",
                g.first_parent_only,
                |s, v| s.graph.first_parent_only = v,
            ),
            (
                "g-author-date",
                "Use author date",
                "Show the author date instead of the commit date.",
                g.use_author_date,
                |s, v| s.graph.use_author_date = v,
            ),
            (
                "g-mute-merges",
                "Mute merge commits",
                "Dim merge commits.",
                g.mute_merge_commits,
                |s, v| s.graph.mute_merge_commits = v,
            ),
            (
                "g-mute-ancestors",
                "Mute non-HEAD commits",
                "Dim commits that are not ancestors of HEAD.",
                g.mute_non_head_ancestors,
                |s, v| s.graph.mute_non_head_ancestors = v,
            ),
            (
                "g-col-date",
                "Date column",
                "",
                g.show_date_column,
                |s, v| s.graph.show_date_column = v,
            ),
            (
                "g-col-author",
                "Author column",
                "",
                g.show_author_column,
                |s, v| s.graph.show_author_column = v,
            ),
            (
                "g-col-commit",
                "Commit column",
                "",
                g.show_commit_column,
                |s, v| s.graph.show_commit_column = v,
            ),
            (
                "g-sbs",
                "Side-by-side diffs",
                "Default diff layout in the details panel.",
                g.diff_side_by_side,
                |s, v| s.graph.diff_side_by_side = v,
            ),
            ("", "", "", false, |_, _| {}),
            ("", "", "", false, |_, _| {}),
        ];
        let toggles = |range: std::ops::Range<usize>| {
            let mut c = card(cx);
            for (id, title, desc, value, set) in &bools[range] {
                if id.is_empty() {
                    continue;
                }
                c = c.child(row(title, desc, toggle(id, *value, *set), cx));
            }
            c
        };

        let mut swatches = div().flex().flex_wrap().gap_2().p_4();
        for (ix, input) in self.color_inputs.iter().enumerate() {
            let value = input.read(cx).value().to_string();
            let color = parse_hex(&value);
            swatches = swatches.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .p_1()
                    .rounded(t.radius)
                    .border_1()
                    .border_color(if color.is_some() { t.border } else { t.danger })
                    .child(
                        div()
                            .size(px(20.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(t.border)
                            .bg(color.unwrap_or(t.transparent)),
                    )
                    .child(
                        div()
                            .w(px(84.))
                            .child(Input::new(input).xsmall().appearance(false)),
                    )
                    .child(
                        Button::new(SharedString::from(format!("color-del-{ix}")))
                            .ghost()
                            .xsmall()
                            .icon(icon(Lucide::X))
                            .tooltip("Remove colour")
                            .disabled(self.color_inputs.len() <= 1)
                            .on_click(move |_, _, cx| {
                                Settings::update(cx, |s| {
                                    if s.graph.colors.len() > 1 && ix < s.graph.colors.len() {
                                        s.graph.colors.remove(ix);
                                    }
                                })
                            }),
                    ),
            );
        }
        let colors_card = card(cx).child(swatches).child(
            div()
                .flex()
                .gap_2()
                .px_4()
                .pb_4()
                .child(
                    Button::new("color-add")
                        .outline()
                        .xsmall()
                        .icon(icon(Lucide::Plus))
                        .label("Add colour")
                        .on_click(|_, _, cx| {
                            Settings::update(cx, |s| s.graph.colors.push("#808080".into()))
                        }),
                )
                .child(
                    Button::new("color-reset")
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::RotateCcw))
                        .label("Reset to defaults")
                        .on_click(|_, _, cx| {
                            Settings::update(cx, |s| {
                                s.graph.colors = GraphSettings::default().colors
                            })
                        }),
                ),
        );

        div()
            .child(section_title(
                "Graph",
                "How the commit graph and table look and what they include.",
                cx,
            ))
            .child(
                group("Drawing", cx).child(
                    card(cx)
                        .child(row(
                            "Edge style",
                            "Shape of the lines between commits.",
                            segmented(
                                "edge-style",
                                g.edge_style,
                                &[
                                    (EdgeStyle::Rounded, "Rounded"),
                                    (EdgeStyle::Angular, "Angular"),
                                ],
                                |s, v| s.graph.edge_style = v,
                                cx,
                            ),
                            cx,
                        ))
                        .child(row(
                            "Row height",
                            "",
                            stepper(
                                "row-height",
                                g.row_height as f64,
                                2.0,
                                18.0,
                                48.0,
                                " px",
                                |s, v| s.graph.row_height = v as f32,
                                cx,
                            ),
                            cx,
                        ))
                        .child(row(
                            "Lane width",
                            "",
                            stepper(
                                "lane-width",
                                g.lane_width as f64,
                                2.0,
                                8.0,
                                40.0,
                                " px",
                                |s, v| s.graph.lane_width = v as f32,
                                cx,
                            ),
                            cx,
                        )),
                ),
            )
            .child(group("Lane colours", cx).child(colors_card))
            .child(
                group("History", cx).child(
                    card(cx)
                        .child(row(
                            "Commit order",
                            "",
                            segmented(
                                "order",
                                g.order,
                                &[
                                    (CommitOrder::Date, "Date"),
                                    (CommitOrder::AuthorDate, "Author date"),
                                    (CommitOrder::Topo, "Topological"),
                                ],
                                |s, v| s.graph.order = v,
                                cx,
                            ),
                            cx,
                        ))
                        .child(row(
                            "Initial commits",
                            "Commits loaded when a repository opens.",
                            stepper(
                                "initial-load",
                                g.initial_load_commits as f64,
                                100.0,
                                100.0,
                                20000.0,
                                "",
                                |s, v| s.graph.initial_load_commits = v as usize,
                                cx,
                            ),
                            cx,
                        ))
                        .child(row(
                            "Load more",
                            "Commits added by “Load more”.",
                            stepper(
                                "load-more",
                                g.load_more_commits as f64,
                                100.0,
                                100.0,
                                20000.0,
                                "",
                                |s, v| s.graph.load_more_commits = v as usize,
                                cx,
                            ),
                            cx,
                        )),
                ),
            )
            .child(group("Content", cx).child(toggles(0..6)))
            .child(group("Table", cx).child(toggles(6..12).child(row(
                "Date format",
                "",
                segmented(
                    "date-format",
                    g.date_format,
                    &[
                        (DateFormat::DateTime, "Date & time"),
                        (DateFormat::Date, "Date"),
                        (DateFormat::Relative, "Relative"),
                        (DateFormat::Iso, "ISO"),
                    ],
                    |s, v| s.graph.date_format = v,
                    cx,
                ),
                cx,
            ))))
            .child(group("Diffs", cx).child(toggles(12..13).child(row(
                "Context lines",
                "Unchanged lines around each change.",
                stepper(
                    "diff-context",
                    g.diff_context_lines as f64,
                    1.0,
                    0.0,
                    20.0,
                    "",
                    |s, v| s.graph.diff_context_lines = v as u32,
                    cx,
                ),
                cx,
            ))))
    }

    fn render_keyboard(&self, cx: &mut Context<Self>) -> Div {
        let t = cx.theme().clone();
        let overrides = Settings::get(cx).keybindings.clone();
        let mut commands = keymap::commands();
        // Group by category, in order of first appearance.
        let mut order: Vec<&'static str> = Vec::new();
        for c in &commands {
            if !order.contains(&c.category) {
                order.push(c.category);
            }
        }
        commands.sort_by_key(|c| order.iter().position(|o| *o == c.category));
        let effective: Vec<_> = commands
            .iter()
            .map(|c| keymap::effective_for(c, &overrides))
            .collect();
        let mut out = div().child(section_title(
            "Keyboard",
            "Click a shortcut to record a new one (Esc cancels). Changes apply immediately.",
            cx,
        ));
        let mut category = "";
        let mut current: Option<Div> = None;
        for (c, eff) in commands.iter().zip(&effective) {
            if c.category != category {
                if let Some(card) = current.take() {
                    out = out.child(group(category, cx).child(card));
                }
                category = c.category;
                current = Some(card(cx));
            }
            let recording = self.recording.as_deref() == Some(c.id.as_str());
            let conflicts: Vec<String> = keymap::conflicts_with(eff, &effective)
                .into_iter()
                .filter_map(|id| {
                    commands
                        .iter()
                        .find(|c| c.id == id)
                        .map(|c| c.label.to_string())
                })
                .collect();
            let id = c.id.clone();
            let id_reset = c.id.clone();
            let id_clear = c.id.clone();
            let keys: Div = if recording {
                div()
                    .text_xs()
                    .text_color(t.primary)
                    .child("Press a key combination…")
            } else if eff.keystrokes.is_empty() {
                div()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child("Unassigned")
            } else {
                div()
                    .flex()
                    .gap_1()
                    .children(eff.keystrokes.iter().flat_map(|k| {
                        keymap::parse_keystrokes(k, cx)
                            .into_iter()
                            .map(Kbd::new)
                            .collect::<Vec<_>>()
                    }))
            };
            let control = div()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div()
                        .id(SharedString::from(format!("kb-{}", c.id)))
                        .min_w(px(150.))
                        .h(px(26.))
                        .px_2()
                        .flex()
                        .items_center()
                        .justify_end()
                        .rounded(t.radius)
                        .border_1()
                        .border_color(if recording {
                            t.primary
                        } else if conflicts.is_empty() {
                            t.transparent
                        } else {
                            t.warning
                        })
                        .cursor_pointer()
                        .hover(|s| s.bg(t.secondary_hover))
                        .child(keys)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.start_recording(id.clone(), w, cx)
                        })),
                )
                .child(
                    Button::new(SharedString::from(format!("kb-reset-{}", c.id)))
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::RotateCcw))
                        .tooltip("Reset to default")
                        .disabled(!eff.overridden)
                        .on_click(move |_, _, cx| set_override(&id_reset, None, cx)),
                )
                .child(
                    Button::new(SharedString::from(format!("kb-clear-{}", c.id)))
                        .ghost()
                        .xsmall()
                        .icon(icon(Lucide::X))
                        .tooltip("Remove shortcut")
                        .disabled(eff.keystrokes.is_empty())
                        .on_click(move |_, _, cx| set_override(&id_clear, Some(String::new()), cx)),
                );
            let desc = if conflicts.is_empty() {
                eff.context
                    .as_deref()
                    .map(|c| {
                        if c.contains("GraphView") {
                            "When the graph is focused".to_string()
                        } else {
                            c.to_string()
                        }
                    })
                    .unwrap_or_default()
            } else {
                format!("⚠ Conflicts with {}", conflicts.join(", "))
            };
            let r = row(&c.label, &desc, control, cx);
            current = current.map(|card| card.child(r));
        }
        if let Some(card) = current.take() {
            out = out.child(group(category, cx).child(card));
        }
        out.child(
            Button::new("kb-reset-all")
                .outline()
                .small()
                .icon(icon(Lucide::RotateCcw))
                .label("Reset all shortcuts")
                .disabled(overrides.is_empty())
                .on_click(|_, _, cx| Settings::update(cx, |s| s.keybindings.clear())),
        )
    }
}

impl Render for SettingsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = cx.theme().clone();
        let nav = div()
            .flex()
            .flex_col()
            .gap_0p5()
            .w(px(200.))
            .flex_shrink_0()
            .p_3()
            .border_r_1()
            .border_color(t.border)
            .bg(t.sidebar)
            .child(
                div()
                    .px_2()
                    .pb_3()
                    .pt_1()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .children(SECTIONS.iter().map(|(section, label, ic)| {
                let selected = *section == self.section;
                let section = *section;
                div()
                    .id(SharedString::from(format!("nav-{label}")))
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1p5()
                    .rounded(t.radius)
                    .text_sm()
                    .cursor_pointer()
                    .when(selected, |d| {
                        d.bg(t.sidebar_accent)
                            .text_color(t.sidebar_accent_foreground)
                            .font_weight(FontWeight::MEDIUM)
                    })
                    .when(!selected, |d| {
                        d.text_color(t.muted_foreground)
                            .hover(|s| s.bg(t.sidebar_accent.opacity(0.6)))
                    })
                    .child(icon(*ic).size(px(15.)))
                    .child(label.to_string())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.section = section;
                        cx.notify();
                    }))
            }))
            .child(div().flex_1())
            .child(
                div()
                    .px_2()
                    .text_xs()
                    .text_color(t.muted_foreground)
                    .child(Settings::path().display().to_string()),
            );

        let content = match self.section {
            Section::General => self.render_general(cx),
            Section::Repositories => self.render_repositories(cx),
            Section::Fetching => self.render_fetching(cx),
            Section::Graph => self.render_graph(cx),
            Section::Board => self.render_board(cx),
            Section::GitActions => self.render_git_actions(cx),
            Section::Keyboard => self.render_keyboard(cx),
        };

        div()
            .id("settings-page")
            .key_context("SettingsPage")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.recording.is_none()
                    && e.keystroke.key == "escape"
                    && !e.keystroke.modifiers.modified()
                    && !window.has_focused_input(cx)
                {
                    cx.emit(CloseSettings);
                }
            }))
            .size_full()
            .flex()
            .flex_row()
            .child(nav)
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(
                        div()
                            .id("settings-scroll")
                            .size_full()
                            .overflow_y_scroll()
                            .child(div().max_w(px(760.)).mx_auto().px_8().py_6().child(content)),
                    )
                    .child(
                        div().absolute().top_3().right_3().child(
                            Button::new("settings-close")
                                .ghost()
                                .small()
                                .icon(icon(Lucide::X))
                                .tooltip("Close settings (Esc)")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(CloseSettings))),
                        ),
                    ),
            )
    }
}
