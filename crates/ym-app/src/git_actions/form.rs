//! A small declarative form dialog used by every git action dialog:
//! text inputs (with live ref-name validation), checkboxes, radio groups and
//! notes, plus a footer with Cancel and a verb-labelled primary button.
//!
//! Keyboard: the first text input is focused, Tab moves between controls,
//! Enter confirms (when valid), Esc cancels. Checkboxes can have an Alt+<key>
//! toggle (shown next to the label).

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::radio::{Radio, RadioGroup};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::validate;

/// Colour of a note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Muted,
    Info,
    Warning,
}

/// How a text field is validated.
#[derive(Clone, Debug, Default)]
pub enum TextRule {
    /// Anything, including empty.
    #[default]
    Any,
    /// A branch / tag name. `existing` names are refused unless the
    /// checkbox `force_key` (if any) is checked, which then reads as
    /// "replace".
    RefName {
        existing: Vec<String>,
        /// "branch" / "tag" for messages.
        noun: &'static str,
        force_key: Option<&'static str>,
    },
}

#[derive(Clone, Debug)]
pub enum FieldSpec {
    Text {
        key: &'static str,
        label: SharedString,
        value: String,
        placeholder: SharedString,
        rule: TextRule,
    },
    Check {
        key: &'static str,
        label: SharedString,
        hint: Option<SharedString>,
        value: bool,
        /// Alt+<letter> toggles the checkbox.
        alt_key: Option<char>,
    },
    Radio {
        key: &'static str,
        label: SharedString,
        options: Vec<SharedString>,
        selected: usize,
    },
    Note {
        key: &'static str,
        text: SharedString,
        tone: Tone,
    },
}

/// What a dialog asks for.
#[derive(Clone, Debug)]
pub struct FormSpec {
    pub title: SharedString,
    pub description: Option<SharedString>,
    pub fields: Vec<FieldSpec>,
    pub ok_label: SharedString,
    pub danger: bool,
    /// Dialog width in px (default 500).
    pub width: f32,
}

impl FormSpec {
    pub fn new(title: impl Into<SharedString>, ok_label: impl Into<SharedString>) -> Self {
        Self {
            title: title.into(),
            description: None,
            fields: Vec::new(),
            ok_label: ok_label.into(),
            danger: false,
            width: 500.,
        }
    }
    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }
    pub fn description(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }
    pub fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
    pub fn text(
        mut self,
        key: &'static str,
        label: impl Into<SharedString>,
        value: impl Into<String>,
        placeholder: impl Into<SharedString>,
        rule: TextRule,
    ) -> Self {
        self.fields.push(FieldSpec::Text {
            key,
            label: label.into(),
            value: value.into(),
            placeholder: placeholder.into(),
            rule,
        });
        self
    }
    pub fn check(mut self, key: &'static str, label: impl Into<SharedString>, value: bool) -> Self {
        self.fields.push(FieldSpec::Check {
            key,
            label: label.into(),
            hint: None,
            value,
            alt_key: None,
        });
        self
    }
    /// A checkbox toggled by Alt+`alt_key` (lowercase letter) while the
    /// dialog is open.
    pub fn check_alt(
        mut self,
        key: &'static str,
        label: impl Into<SharedString>,
        alt_key: char,
        value: bool,
    ) -> Self {
        self.fields.push(FieldSpec::Check {
            key,
            label: label.into(),
            hint: None,
            value,
            alt_key: Some(alt_key.to_ascii_lowercase()),
        });
        self
    }
    pub fn check_hint(
        mut self,
        key: &'static str,
        label: impl Into<SharedString>,
        hint: impl Into<SharedString>,
        value: bool,
    ) -> Self {
        self.fields.push(FieldSpec::Check {
            key,
            label: label.into(),
            hint: Some(hint.into()),
            value,
            alt_key: None,
        });
        self
    }
    pub fn radio(
        mut self,
        key: &'static str,
        label: impl Into<SharedString>,
        options: Vec<SharedString>,
        selected: usize,
    ) -> Self {
        self.fields.push(FieldSpec::Radio {
            key,
            label: label.into(),
            options,
            selected,
        });
        self
    }
    pub fn note(mut self, key: &'static str, text: impl Into<SharedString>, tone: Tone) -> Self {
        self.fields.push(FieldSpec::Note {
            key,
            text: text.into(),
            tone,
        });
        self
    }
}

/// The values the user confirmed.
#[derive(Clone, Debug, Default)]
pub struct FormValues {
    texts: HashMap<&'static str, String>,
    checks: HashMap<&'static str, bool>,
    choices: HashMap<&'static str, usize>,
}

impl FormValues {
    /// Trimmed text of a text field ("" when missing).
    pub fn text(&self, key: &str) -> String {
        self.texts
            .get(key)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }
    pub fn check(&self, key: &str) -> bool {
        self.checks.get(key).copied().unwrap_or(false)
    }
    pub fn choice(&self, key: &str) -> usize {
        self.choices.get(key).copied().unwrap_or(0)
    }
}

enum FieldState {
    Text {
        input: Entity<InputState>,
        rule: TextRule,
        error: Option<String>,
        warning: Option<String>,
    },
    Check {
        hint: Option<SharedString>,
        value: bool,
        alt_key: Option<char>,
    },
    Radio {
        options: Vec<SharedString>,
        selected: usize,
    },
    Note {
        text: SharedString,
        tone: Tone,
    },
}

struct Field {
    key: &'static str,
    label: SharedString,
    state: FieldState,
    /// Hidden fields (e.g. the "replace" checkbox while the name is new).
    visible: bool,
}

type OnConfirm = Rc<dyn Fn(FormValues, &mut Window, &mut App)>;
type OnCheck = Rc<dyn Fn(&mut FormDialog, &'static str, bool, &mut Context<FormDialog>)>;

pub struct FormDialog {
    spec_title: SharedString,
    description: Option<SharedString>,
    fields: Vec<Field>,
    ok_label: SharedString,
    danger: bool,
    on_confirm: OnConfirm,
    on_check: Option<OnCheck>,
    /// Focused when the form has no text input, so Alt+<key> toggles and
    /// Enter reach the dialog.
    focus: FocusHandle,
    _subs: Vec<Subscription>,
}

impl FormDialog {
    fn new(
        spec: FormSpec,
        on_confirm: OnConfirm,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut subs = Vec::new();
        let fields = spec
            .fields
            .into_iter()
            .map(|f| match f {
                FieldSpec::Text {
                    key,
                    label,
                    value,
                    placeholder,
                    rule,
                } => {
                    let input = cx.new(|cx| {
                        InputState::new(window, cx)
                            .placeholder(placeholder)
                            .default_value(value)
                    });
                    subs.push(cx.subscribe(&input, |this, _, e: &InputEvent, cx| {
                        if matches!(e, InputEvent::Change) {
                            this.validate(cx);
                            cx.notify();
                        }
                    }));
                    Field {
                        key,
                        label,
                        state: FieldState::Text {
                            input,
                            rule,
                            error: None,
                            warning: None,
                        },
                        visible: true,
                    }
                }
                FieldSpec::Check {
                    key,
                    label,
                    hint,
                    value,
                    alt_key,
                } => Field {
                    key,
                    label,
                    state: FieldState::Check {
                        hint,
                        value,
                        alt_key,
                    },
                    visible: true,
                },
                FieldSpec::Radio {
                    key,
                    label,
                    options,
                    selected,
                } => Field {
                    key,
                    label,
                    state: FieldState::Radio { options, selected },
                    visible: true,
                },
                FieldSpec::Note { key, text, tone } => Field {
                    key,
                    label: SharedString::default(),
                    state: FieldState::Note { text, tone },
                    visible: true,
                },
            })
            .collect();
        let mut this = Self {
            spec_title: spec.title,
            description: spec.description,
            fields,
            ok_label: spec.ok_label,
            danger: spec.danger,
            on_confirm,
            on_check: None,
            focus: cx.focus_handle(),
            _subs: subs,
        };
        this.validate(cx);
        this
    }

    /// Replace the text of a note (e.g. after a background computation).
    pub fn set_note(
        &mut self,
        key: &str,
        text: impl Into<SharedString>,
        tone: Tone,
        cx: &mut Context<Self>,
    ) {
        let text: SharedString = text.into();
        for f in &mut self.fields {
            if f.key == key {
                f.state = FieldState::Note {
                    text: text.clone(),
                    tone,
                };
                f.visible = true;
            }
        }
        cx.notify();
    }

    pub fn set_check(&mut self, key: &str, value: bool, cx: &mut Context<Self>) {
        for f in &mut self.fields {
            if f.key == key
                && let FieldState::Check { value: v, .. } = &mut f.state
            {
                *v = value;
            }
        }
        self.validate(cx);
        cx.notify();
    }

    pub fn check_value(&self, key: &str) -> bool {
        self.fields
            .iter()
            .any(|f| f.key == key && matches!(f.state, FieldState::Check { value: true, .. }))
    }

    fn set_visible(&mut self, key: &str, visible: bool) {
        for f in &mut self.fields {
            if f.key == key {
                f.visible = visible;
            }
        }
    }

    fn validate(&mut self, cx: &mut Context<Self>) {
        // Force checkboxes appear only when the name already exists.
        let mut force_states: Vec<(&'static str, bool)> = Vec::new();
        let checks: HashMap<&'static str, bool> = self
            .fields
            .iter()
            .filter_map(|f| match f.state {
                FieldState::Check { value, .. } => Some((f.key, value)),
                _ => None,
            })
            .collect();
        for f in &mut self.fields {
            if let FieldState::Text {
                input,
                rule,
                error,
                warning,
            } = &mut f.state
            {
                let value = input.read(cx).value().trim().to_string();
                *error = None;
                *warning = None;
                if let TextRule::RefName {
                    existing,
                    noun,
                    force_key,
                } = rule
                {
                    if let Err(e) = validate::ref_name(&value) {
                        // Don't shout at an empty, untouched field.
                        *error = Some(e);
                    } else if existing.iter().any(|e| e == &value) {
                        match force_key {
                            Some(k) => {
                                force_states.push((k, true));
                                if checks.get(k).copied().unwrap_or(false) {
                                    *warning = Some(format!(
                                        "The existing {noun} “{value}” will be replaced"
                                    ));
                                } else {
                                    *error =
                                        Some(format!("A {noun} named “{value}” already exists"));
                                }
                            }
                            None => {
                                *error = Some(format!("A {noun} named “{value}” already exists"))
                            }
                        }
                    } else if let Some(k) = force_key {
                        force_states.push((k, false));
                    }
                }
            }
        }
        for (k, visible) in force_states {
            self.set_visible(k, visible);
        }
    }

    fn is_valid(&self, cx: &App) -> bool {
        let _ = cx;
        !self
            .fields
            .iter()
            .any(|f| matches!(&f.state, FieldState::Text { error: Some(_), .. }))
    }

    fn values(&self, cx: &App) -> FormValues {
        let mut v = FormValues::default();
        for f in &self.fields {
            match &f.state {
                FieldState::Text { input, .. } => {
                    v.texts.insert(f.key, input.read(cx).value().to_string());
                }
                FieldState::Check { value, .. } => {
                    v.checks.insert(f.key, *value && f.visible);
                }
                FieldState::Radio { selected, .. } => {
                    v.choices.insert(f.key, *selected);
                }
                FieldState::Note { .. } => {}
            }
        }
        v
    }

    /// Validate and, when valid, hand the values to the confirm callback
    /// (deferred, so it may open follow-up dialogs). Returns whether the
    /// dialog should close.
    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.validate(cx);
        if !self.is_valid(cx) {
            cx.notify();
            return false;
        }
        let values = self.values(cx);
        let on_confirm = self.on_confirm.clone();
        window.defer(cx, move |window, cx| on_confirm(values, window, cx));
        true
    }

    fn focus_first(&self, window: &mut Window, cx: &mut Context<Self>) {
        for f in &self.fields {
            if let FieldState::Text { input, .. } = &f.state {
                input.update(cx, |i, cx| {
                    i.focus(window, cx);
                    i.select_all(window, cx);
                });
                return;
            }
        }
        // No text input: focus the form itself so Alt+<key> toggles work
        // and Enter / Esc reach the dialog.
        self.focus.focus(window, cx);
    }

    /// Alt+<letter>: toggle the matching checkbox. Returns whether handled.
    fn handle_alt_key(&mut self, ks: &Keystroke, cx: &mut Context<Self>) -> bool {
        let m = &ks.modifiers;
        if !m.alt || m.control || m.platform || m.shift || m.function {
            return false;
        }
        let mut chars = ks.key.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return false;
        };
        let c = c.to_ascii_lowercase();
        let hit = self.fields.iter().find_map(|f| match f.state {
            FieldState::Check {
                alt_key: Some(k),
                value,
                ..
            } if k == c && f.visible => Some((f.key, value)),
            _ => None,
        });
        match hit {
            Some((key, value)) => {
                self.toggle(key, !value, cx);
                true
            }
            None => false,
        }
    }

    fn toggle(&mut self, key: &'static str, value: bool, cx: &mut Context<Self>) {
        self.set_check(key, value, cx);
        if let Some(on_check) = self.on_check.clone() {
            on_check(self, key, value, cx);
        }
    }
}

impl Render for FormDialog {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let tone_color = |tone: Tone| match tone {
            Tone::Muted => theme.muted_foreground,
            Tone::Info => theme.foreground,
            Tone::Warning => theme.warning,
        };
        let mut body = v_flex().gap_3().text_sm();
        if let Some(d) = &self.description {
            body = body.child(div().text_color(theme.foreground).child(d.clone()));
        }
        for (ix, f) in self.fields.iter().enumerate() {
            if !f.visible || matches!(&f.state, FieldState::Note { text, .. } if text.is_empty()) {
                continue;
            }
            let key = f.key;
            let el: AnyElement = match &f.state {
                FieldState::Text {
                    input,
                    error,
                    warning,
                    ..
                } => v_flex()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(f.label.clone()),
                    )
                    .child(Input::new(input))
                    // An empty field is invalid but not worth a red message.
                    .when_some(
                        error
                            .clone()
                            .filter(|_| !input.read(cx).value().trim().is_empty()),
                        |d, e| d.child(div().text_xs().text_color(theme.danger).child(e)),
                    )
                    .when_some(warning.clone(), |d, w| {
                        d.child(div().text_xs().text_color(theme.warning).child(w))
                    })
                    .into_any_element(),
                FieldState::Check {
                    hint,
                    value,
                    alt_key,
                } => v_flex()
                    .gap_0p5()
                    .child(
                        h_flex()
                            .gap_2()
                            .items_center()
                            .child(
                                Checkbox::new(("form-check", ix))
                                    .label(f.label.clone())
                                    .checked(*value)
                                    .on_click(cx.listener(move |this, v: &bool, _, cx| {
                                        this.toggle(key, *v, cx)
                                    })),
                            )
                            .when_some(*alt_key, |d, k| {
                                d.child(
                                    div()
                                        .flex_none()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(alt_hint(k)),
                                )
                            }),
                    )
                    .when_some(hint.clone(), |d, h| {
                        d.child(
                            div()
                                .pl(px(24.))
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(h),
                        )
                    })
                    .into_any_element(),
                FieldState::Radio { options, selected } => v_flex()
                    .gap_1()
                    .when(!f.label.is_empty(), |d| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(f.label.clone()),
                        )
                    })
                    .child(
                        RadioGroup::vertical(("form-radio", ix))
                            .selected_index(Some(*selected))
                            .children(options.iter().enumerate().map(|(oi, o)| {
                                Radio::new(("form-radio-opt", ix * 32 + oi)).label(o.clone())
                            }))
                            .on_click(cx.listener(move |this, i: &usize, _, cx| {
                                for f in &mut this.fields {
                                    if f.key == key
                                        && let FieldState::Radio { selected, .. } = &mut f.state
                                    {
                                        *selected = *i;
                                    }
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
                FieldState::Note { text, tone } => div()
                    .text_xs()
                    .text_color(tone_color(*tone))
                    .child(text.clone())
                    .into_any_element(),
            };
            body = body.child(el);
        }

        let valid = self.is_valid(cx);
        let ok = Button::new("form-ok")
            .label(self.ok_label.clone())
            .disabled(!valid)
            .map(|b| if self.danger { b.danger() } else { b.primary() })
            .on_click(cx.listener(|this, _, window, cx| {
                if this.confirm(window, cx) {
                    window.close_dialog(cx);
                }
            }));
        let cancel = Button::new("form-cancel")
            .label("Cancel")
            .on_click(|_, window, cx| window.close_dialog(cx));
        v_flex()
            .id(SharedString::from(format!("form-{}", self.spec_title)))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                if this.handle_alt_key(&e.keystroke, cx) {
                    cx.stop_propagation();
                }
            }))
            .gap_4()
            .child(body)
            // OK comes first in focus order (Enter on it confirms), but
            // renders right of Cancel.
            .child(
                h_flex()
                    .flex_row_reverse()
                    .justify_end()
                    .gap_2()
                    .child(ok)
                    .child(cancel),
            )
    }
}

/// "Alt+S" / "⌥S" hint for a checkbox toggle.
pub fn alt_hint(key: char) -> String {
    let k = key.to_ascii_uppercase();
    if cfg!(target_os = "macos") {
        format!("⌥{k}")
    } else {
        format!("Alt+{k}")
    }
}

/// Open `spec` as a modal dialog. `on_confirm` runs after the dialog closed.
pub fn open(
    spec: FormSpec,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(FormValues, &mut Window, &mut App) + 'static,
) -> Entity<FormDialog> {
    open_with(spec, None, window, cx, on_confirm)
}

/// Like [`open`], with a hook that runs when a checkbox toggles (to keep
/// mutually exclusive options consistent).
pub fn open_with(
    spec: FormSpec,
    on_check: Option<OnCheck>,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(FormValues, &mut Window, &mut App) + 'static,
) -> Entity<FormDialog> {
    let title = spec.title.clone();
    let danger = spec.danger;
    let width = spec.width;
    let form = cx.new(|cx| {
        let mut f = FormDialog::new(spec, Rc::new(on_confirm), window, cx);
        f.on_check = on_check;
        f
    });
    let first = Cell::new(true);
    let handle = form.clone();
    window.open_dialog(cx, move |dialog, window, cx| {
        if first.replace(false) {
            let f = handle.clone();
            f.update(cx, |f, cx| f.focus_first(window, cx));
        }
        let ok_form = handle.clone();
        dialog
            .title(title.clone())
            .w(px(width))
            .overlay_closable(!danger)
            .on_ok(move |_, window, cx| ok_form.update(cx, |f, cx| f.confirm(window, cx)))
            .child(handle.clone())
    });
    form
}

/// A plain confirmation: description + verb button.
pub fn confirm(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    ok_label: impl Into<SharedString>,
    danger: bool,
    window: &mut Window,
    cx: &mut App,
    on_confirm: impl Fn(&mut Window, &mut App) + 'static,
) {
    let mut spec = FormSpec::new(title, ok_label).description(description);
    if danger {
        spec = spec.danger();
    }
    open(spec, window, cx, move |_, w, cx| on_confirm(w, cx));
}
