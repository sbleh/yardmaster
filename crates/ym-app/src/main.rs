//! Yardmaster desktop app.
//!
//! Module ownership (see docs/ARCHITECTURE.md):
//! * `actions`      — every user command (shared; add new ones at the end of the list).
//! * `repo_model`   — per-repo state entity: loading, fetching, watcher, actions.
//! * `settings`     — persisted settings (`settings::graph` belongs to the graph view).
//! * `workspace`    — window shell: sidebar, toolbar, repo switching, settings page.
//! * `graph_view`   — commit table + graph painting + find.
//! * `details`      — commit details panel + diff viewer.
//! * `git_actions`  — dialogs and progress/error UI for git actions.

mod actions;
mod board_view;
mod details;
mod git_actions;
mod graph_view;
mod repo_model;
mod settings;
mod shell_env;
mod theme;
mod workspace;

use gpui_kit::*;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    #[cfg(target_os = "macos")]
    shell_env::import_login_shell_path();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(|cx| {
            gpui_kit::init(cx);
            settings::init(cx);
            theme::init(cx);
            actions::init(cx);
            let base = gpui_kit::component::TitleBar::window_options();
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::centered(None, size(px(1440.), px(900.)), cx)),
                window_min_size: Some(size(px(720.), px(420.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Yardmaster".into()),
                    ..gpui_kit::component::TitleBar::title_bar_options()
                }),
                app_id: Some("io.yardmaster.app".into()),
                ..base
            };
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| workspace::Workspace::new(window, cx))
            })
            .expect("failed to open window");
            cx.activate(true);
        });
}
