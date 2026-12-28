//! Pinned branch lanes: editing the per-repository list (sidebar dialog,
//! "Pin Branch to Lane" on ref badges). Resolution of names to commits lives
//! in [`super::rows::resolve_pins`], the lane layout in `ym_graph`.

use std::path::{Path, PathBuf};

use gpui_kit::{App, SharedString, Window};

use crate::git_actions::form::{self, FormSpec, TextRule, Tone};
use crate::settings::Settings;

/// Split a comma / whitespace separated list into names (blank and
/// repeated names dropped, order kept).
pub fn parse_list(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in text.split(|c: char| c == ',' || c.is_whitespace()) {
        let name = name.trim();
        if !name.is_empty() && !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    }
    out
}

/// The pinnable branch name of a ref: `origin/dev` → `dev`, `dev` → `dev`.
pub fn pin_name(ref_name: &str, remote: Option<&str>) -> String {
    match remote {
        Some(r) => ref_name
            .strip_prefix(r)
            .and_then(|s| s.strip_prefix('/'))
            .unwrap_or(ref_name)
            .to_string(),
        None => ref_name.to_string(),
    }
}

/// Whether `name` is pinned in the repository at `root`.
pub fn is_pinned(root: &Path, name: &str, cx: &App) -> bool {
    Settings::get(cx)
        .pinned_branches_for(root)
        .iter()
        .any(|n| n == name)
}

/// Pin (append) or unpin `name` in the repository at `root`. Writes the
/// repository's own order, starting from the default order the first time.
pub fn toggle_pin(root: &Path, name: &str, cx: &mut App) {
    let root = root.to_path_buf();
    let name = name.to_string();
    Settings::update(cx, |s| {
        let mut list = s.pinned_branches_for(&root);
        if let Some(i) = list.iter().position(|n| *n == name) {
            list.remove(i);
        } else {
            list.push(name);
        }
        s.set_repo_pinned_branches(&root, Some(list));
    });
}

/// "Branch Order…" dialog for the repository / submodule at `path`: the
/// default order or its own.
pub fn pinned_branches_dialog(path: PathBuf, label: String, window: &mut Window, cx: &mut App) {
    let s = Settings::get(cx);
    let custom = s.repo_pinned_branches(&path);
    let global = crate::settings::default_branch_order();
    let global_text = global.join(", ");
    let spec = FormSpec::new(format!("Branch order of {label}"), "Save")
        .width(560.)
        .description(
            "Long-lived branches in promotion order, production first: they get fixed \
             lanes at the left of the graph and the top row of the board, and \
             \"Merge into …\" follows this order. A name uses the local branch or \
             origin/<name>, whichever is newer; branches the repository doesn't have \
             are skipped.",
        )
        .radio(
            "mode",
            "",
            vec![
                SharedString::from(format!("Default ({global_text})")),
                SharedString::from("Own order for this repository:"),
            ],
            usize::from(custom.is_some()),
        )
        .text(
            "names",
            "Branches, production first (comma-separated, empty = none)",
            custom.clone().unwrap_or_else(|| global.clone()).join(", "),
            "e.g. main, staging, dev",
            TextRule::Any,
        )
        .note(
            "hint",
            "Also in Settings → Repositories. Right-click a branch label in the graph \
             to pin or unpin it.",
            Tone::Muted,
        );
    let had_custom = custom.is_some();
    form::open(spec, window, cx, move |v, _, cx| {
        let list = parse_list(&v.text("names"));
        // Editing the list counts as choosing a custom one, unless the user
        // switched an existing custom list back to the global one.
        let custom = v.choice("mode") == 1 || (!had_custom && list != global);
        let path = path.clone();
        Settings::update(cx, |s| {
            s.set_repo_pinned_branches(&path, custom.then_some(list))
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_and_names() {
        assert_eq!(
            parse_list(" main, staging  dev,,main ,"),
            vec!["main", "staging", "dev"]
        );
        assert!(parse_list("  ").is_empty());
        assert_eq!(pin_name("origin/feature/x", Some("origin")), "feature/x");
        assert_eq!(pin_name("dev", None), "dev");
    }

    #[test]
    fn repo_override_round_trip() {
        let mut s = Settings::default();
        let root = Path::new("/nonexistent/repo");
        assert_eq!(
            s.pinned_branches_for(root),
            crate::settings::default_branch_order()
        );
        s.set_repo_pinned_branches(root, Some(vec!["dev".into()]));
        assert_eq!(s.pinned_branches_for(root), vec!["dev".to_string()]);
        assert_eq!(
            s.pinned_branches_for(Path::new("/other")),
            crate::settings::default_branch_order()
        );
        s.set_repo_pinned_branches(root, Some(Vec::new()));
        assert!(s.pinned_branches_for(root).is_empty(), "empty = off");
        s.set_repo_pinned_branches(root, None);
        assert_eq!(
            s.pinned_branches_for(root),
            crate::settings::default_branch_order()
        );
    }
}
