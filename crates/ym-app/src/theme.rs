//! App theme on top of gpui-component's theme (owned by the workspace work stream).
//!
//! Two calm, slate-based themes ("Yardmaster Dark" / "Yardmaster Light") are
//! registered with gpui-component's theme registry. The `appearance.theme`
//! setting picks one (or follows the OS), `appearance.ui_font_size` sets the
//! base font size. Both apply live when settings change.

use gpui_kit::component::{Theme, ThemeMode as UiThemeMode, ThemeRegistry};
use gpui_kit::*;

use crate::settings::{Settings, ThemeMode};

const THEMES: &str = r##"{
  "name": "Yardmaster",
  "author": "yardmaster",
  "themes": [
    {
      "name": "Yardmaster Dark",
      "mode": "dark",
      "radius": 6,
      "radius.lg": 10,
      "shadow": true,
      "colors": {
        "background": "#17191e",
        "foreground": "#d9dce3",
        "border": "#272a31",
        "accent.background": "#262a32",
        "accent.foreground": "#eef0f4",
        "accordion.background": "#17191e",
        "group_box.background": "#1b1e23",
        "group_box.foreground": "#d9dce3",
        "caret": "#e6e8ec",
        "danger.background": "#e5534b",
        "danger.foreground": "#ffffff",
        "danger.hover.background": "#f06a62",
        "danger.active.background": "#cf463f",
        "description_list_label.background": "#1b1e23",
        "description_list_label.foreground": "#c9ccd3",
        "drag_border": "#4f8cff",
        "drop_target.background": "#4f8cff1f",
        "info.background": "#3fa7d6",
        "info.foreground": "#ffffff",
        "input.border": "#30343c",
        "link": "#77a6ff",
        "link.active": "#5d8ef0",
        "link.hover": "#93b8ff",
        "list.background": "#17191e",
        "list.active.background": "#4f8cff24",
        "list.active.border": "#4f8cff",
        "list.even.background": "#191b20",
        "list.head.background": "#1a1c21",
        "list.hover.background": "#1f2228",
        "list.highlight.foreground": "#77a6ff",
        "muted.background": "#22252b",
        "muted.foreground": "#8b919c",
        "popover.background": "#1d2026",
        "popover.foreground": "#e2e4e9",
        "primary.background": "#4f8cff",
        "primary.foreground": "#ffffff",
        "primary.hover.background": "#6a9dff",
        "primary.active.background": "#3f7af0",
        "progress_bar.background": "#4f8cff",
        "ring": "#4f8cff",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#ffffff26",
        "scrollbar.thumb.hover.background": "#ffffff40",
        "secondary.background": "#23262d",
        "secondary.foreground": "#d9dce3",
        "secondary.hover.background": "#2b2f37",
        "secondary.active.background": "#30343d",
        "selection.background": "#4f8cff59",
        "sidebar.background": "#131519",
        "sidebar.foreground": "#c9ccd3",
        "sidebar.border": "#22252b",
        "sidebar.accent.background": "#22262e",
        "sidebar.accent.foreground": "#ffffff",
        "sidebar.primary.background": "#4f8cff",
        "sidebar.primary.foreground": "#ffffff",
        "skeleton.background": "#24272e",
        "slider.bar.background": "#4f8cff",
        "slider.thumb.background": "#ffffff",
        "success.background": "#3fb27f",
        "success.foreground": "#ffffff",
        "warning.background": "#d9a441",
        "warning.foreground": "#17191e",
        "switch.background": "#3a3f48",
        "tab.background": "#00000000",
        "tab.active.background": "#17191e",
        "tab.active.foreground": "#eef0f4",
        "tab.foreground": "#9aa0aa",
        "tab_bar.background": "#131519",
        "tab_bar.segmented.background": "#1d2026",
        "table.background": "#17191e",
        "table.active.background": "#4f8cff24",
        "table.active.border": "#4f8cff",
        "table.even.background": "#191b20",
        "table.head.background": "#1a1c21",
        "table.head.foreground": "#8b919c",
        "table.hover.background": "#1f2228",
        "table.row.border": "#22252b",
        "title_bar.background": "#131519",
        "title_bar.border": "#22252b",
        "status_bar.background": "#131519",
        "status_bar.border": "#22252b",
        "overlay": "#00000080",
        "window.border": "#2a2d34",
        "base.red": "#ef6b63",
        "base.red.light": "#f59c96",
        "base.green": "#4cc38a",
        "base.green.light": "#86dbb2",
        "base.blue": "#5b9bff",
        "base.blue.light": "#9cc2ff",
        "base.yellow": "#e5b454",
        "base.yellow.light": "#f0d08f",
        "base.magenta": "#c084fc",
        "base.magenta.light": "#d8b4fe",
        "base.cyan": "#3fc1c9",
        "base.cyan.light": "#8fdde2"
      }
    },
    {
      "name": "Yardmaster Light",
      "mode": "light",
      "radius": 6,
      "radius.lg": 10,
      "shadow": true,
      "colors": {
        "background": "#ffffff",
        "foreground": "#1f2328",
        "border": "#e3e6ea",
        "accent.background": "#eef1f5",
        "accent.foreground": "#1f2328",
        "accordion.background": "#ffffff",
        "group_box.background": "#f6f7f9",
        "group_box.foreground": "#1f2328",
        "caret": "#1f2328",
        "danger.background": "#d1453b",
        "danger.foreground": "#ffffff",
        "danger.hover.background": "#e0564c",
        "danger.active.background": "#b93a31",
        "description_list_label.background": "#f6f7f9",
        "description_list_label.foreground": "#3b4048",
        "drag_border": "#2f6fed",
        "drop_target.background": "#2f6fed1a",
        "info.background": "#1f8fc0",
        "info.foreground": "#ffffff",
        "input.border": "#d9dde3",
        "link": "#2f6fed",
        "link.active": "#2559c4",
        "link.hover": "#4b84f5",
        "list.background": "#ffffff",
        "list.active.background": "#2f6fed1a",
        "list.active.border": "#2f6fed",
        "list.even.background": "#fafbfc",
        "list.head.background": "#f8f9fa",
        "list.hover.background": "#f3f5f8",
        "list.highlight.foreground": "#2f6fed",
        "muted.background": "#f1f3f5",
        "muted.foreground": "#6b7280",
        "popover.background": "#ffffff",
        "popover.foreground": "#1f2328",
        "primary.background": "#2f6fed",
        "primary.foreground": "#ffffff",
        "primary.hover.background": "#4b84f5",
        "primary.active.background": "#2559c4",
        "progress_bar.background": "#2f6fed",
        "ring": "#2f6fed",
        "scrollbar.background": "#00000000",
        "scrollbar.thumb.background": "#00000026",
        "scrollbar.thumb.hover.background": "#00000040",
        "secondary.background": "#f1f3f5",
        "secondary.foreground": "#1f2328",
        "secondary.hover.background": "#e8ebef",
        "secondary.active.background": "#dfe3e8",
        "selection.background": "#2f6fed40",
        "sidebar.background": "#f6f7f9",
        "sidebar.foreground": "#2b3038",
        "sidebar.border": "#e3e6ea",
        "sidebar.accent.background": "#e7eaef",
        "sidebar.accent.foreground": "#111418",
        "sidebar.primary.background": "#2f6fed",
        "sidebar.primary.foreground": "#ffffff",
        "skeleton.background": "#eceff3",
        "slider.bar.background": "#2f6fed",
        "slider.thumb.background": "#ffffff",
        "success.background": "#1f9d63",
        "success.foreground": "#ffffff",
        "warning.background": "#c98a12",
        "warning.foreground": "#ffffff",
        "switch.background": "#cfd4db",
        "tab.background": "#00000000",
        "tab.active.background": "#ffffff",
        "tab.active.foreground": "#1f2328",
        "tab.foreground": "#5b616b",
        "tab_bar.background": "#f6f7f9",
        "tab_bar.segmented.background": "#eef1f5",
        "table.background": "#ffffff",
        "table.active.background": "#2f6fed1a",
        "table.active.border": "#2f6fed",
        "table.even.background": "#fafbfc",
        "table.head.background": "#f8f9fa",
        "table.head.foreground": "#6b7280",
        "table.hover.background": "#f3f5f8",
        "table.row.border": "#eef0f3",
        "title_bar.background": "#f6f7f9",
        "title_bar.border": "#e3e6ea",
        "status_bar.background": "#f6f7f9",
        "status_bar.border": "#e3e6ea",
        "overlay": "#0000001a",
        "window.border": "#dfe2e6",
        "base.red": "#d1453b",
        "base.red.light": "#ef8a83",
        "base.green": "#1f9d63",
        "base.green.light": "#5cc597",
        "base.blue": "#2f6fed",
        "base.blue.light": "#7aa5f7",
        "base.yellow": "#b7820f",
        "base.yellow.light": "#e1b24d",
        "base.magenta": "#9b51e0",
        "base.magenta.light": "#c69af0",
        "base.cyan": "#0e9aa7",
        "base.cyan.light": "#55c4cd"
      }
    }
  ]
}"##;

const DARK_NAME: &str = "Yardmaster Dark";
const LIGHT_NAME: &str = "Yardmaster Light";

pub fn init(cx: &mut App) {
    if let Err(err) = ThemeRegistry::global_mut(cx).load_themes_from_str(THEMES) {
        log::error!("loading themes failed: {err:#}");
    }
    let (dark, light) = {
        let reg = ThemeRegistry::global(cx);
        (
            reg.themes().get(DARK_NAME).cloned(),
            reg.themes().get(LIGHT_NAME).cloned(),
        )
    };
    Theme::update(cx, |theme| {
        if let Some(dark) = dark {
            theme.dark_theme = dark;
        }
        if let Some(light) = light {
            theme.light_theme = light;
        }
    });
    apply(cx);
    cx.observe_global::<Settings>(|cx| {
        let s = &Settings::get(cx).appearance;
        let wanted = (resolve_mode(s.theme, cx), s.ui_font_size);
        if cx.try_global::<Applied>().is_none_or(|a| a.0 != wanted) {
            apply(cx);
        }
    })
    .detach();
}

struct Applied((UiThemeMode, f32));
impl Global for Applied {}

fn resolve_mode(mode: ThemeMode, cx: &App) -> UiThemeMode {
    match mode {
        ThemeMode::Dark => UiThemeMode::Dark,
        ThemeMode::Light => UiThemeMode::Light,
        ThemeMode::System => match cx.window_appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => UiThemeMode::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => UiThemeMode::Dark,
        },
    }
}

/// Apply the theme + font size from settings (also called when the OS
/// appearance changes while following the system theme).
pub fn apply(cx: &mut App) {
    let appearance = Settings::get(cx).appearance.clone();
    let mode = resolve_mode(appearance.theme, cx);
    Theme::change(mode, None, cx);
    let size = appearance.ui_font_size.clamp(10.0, 20.0);
    Theme::update(cx, |theme| {
        theme.font_size = px(size);
        theme.mono_font_size = px(size - 1.0);
        // Syntax colours must follow the UI mode, or diffs are unreadable in dark mode.
        theme.highlight_theme = match mode {
            UiThemeMode::Dark => gpui_kit::component::highlighter::HighlightTheme::default_dark(),
            UiThemeMode::Light => gpui_kit::component::highlighter::HighlightTheme::default_light(),
        };
    });
    cx.set_global(Applied((mode, appearance.ui_font_size)));
}
