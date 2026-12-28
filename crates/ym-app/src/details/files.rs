//! Changed-file list and tree (folders first, compacted single-child chains).

use std::collections::{BTreeMap, HashSet};

use gpui_kit::Hsla;
use gpui_kit::component::Theme;
use ym_core::{ChangeKind, FileChange};

/// One visible line of the file view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FileEntry {
    Dir {
        /// Display name (may be `a/b/c` when compacted).
        name: String,
        /// Full path of the directory (key for collapsing).
        path: String,
        depth: usize,
        collapsed: bool,
    },
    File {
        /// Index into the details' `files`.
        index: usize,
        name: String,
        depth: usize,
    },
}

#[derive(Default)]
struct Node {
    dirs: BTreeMap<String, Node>,
    files: Vec<(String, usize)>,
}

/// Flat list (sorted by path).
pub fn list_entries(files: &[FileChange]) -> Vec<FileEntry> {
    let mut idx: Vec<usize> = (0..files.len()).collect();
    idx.sort_by(|&a, &b| files[a].path.cmp(&files[b].path));
    idx.into_iter()
        .map(|i| FileEntry::File {
            index: i,
            name: files[i].path.clone(),
            depth: 0,
        })
        .collect()
}

/// Tree entries, skipping the contents of collapsed directories.
pub fn tree_entries(files: &[FileChange], collapsed: &HashSet<String>) -> Vec<FileEntry> {
    let mut root = Node::default();
    for (i, f) in files.iter().enumerate() {
        let mut parts: Vec<&str> = f.path.split('/').collect();
        let name = parts.pop().unwrap_or_default().to_string();
        let mut node = &mut root;
        for p in parts {
            node = node.dirs.entry(p.to_string()).or_default();
        }
        node.files.push((name, i));
    }
    let mut out = Vec::new();
    walk(&root, "", 0, collapsed, &mut out);
    out
}

fn walk(
    node: &Node,
    prefix: &str,
    depth: usize,
    collapsed: &HashSet<String>,
    out: &mut Vec<FileEntry>,
) {
    for (name, child) in &node.dirs {
        // Compact chains of single-child directories.
        let mut display = name.clone();
        let mut path = join(prefix, name);
        let mut cur = child;
        while cur.files.is_empty() && cur.dirs.len() == 1 {
            let (n, c) = cur.dirs.iter().next().expect("one dir");
            display = format!("{display}/{n}");
            path = join(&path, n);
            cur = c;
        }
        let is_collapsed = collapsed.contains(&path);
        out.push(FileEntry::Dir {
            name: display,
            path: path.clone(),
            depth,
            collapsed: is_collapsed,
        });
        if !is_collapsed {
            walk(cur, &path, depth + 1, collapsed, out);
        }
    }
    let mut files = node.files.clone();
    files.sort();
    for (name, index) in files {
        out.push(FileEntry::File { index, name, depth });
    }
}

fn join(prefix: &str, name: &str) -> String {
    if prefix.is_empty() {
        name.to_string()
    } else {
        format!("{prefix}/{name}")
    }
}

/// Short letter for a change kind.
pub fn kind_letter(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "A",
        ChangeKind::Modified => "M",
        ChangeKind::Deleted => "D",
        ChangeKind::Renamed => "R",
        ChangeKind::Copied => "C",
        ChangeKind::TypeChanged => "T",
        ChangeKind::Untracked => "U",
        ChangeKind::Conflicted => "!",
    }
}

pub fn kind_label(kind: ChangeKind) -> &'static str {
    match kind {
        ChangeKind::Added => "Added",
        ChangeKind::Modified => "Modified",
        ChangeKind::Deleted => "Deleted",
        ChangeKind::Renamed => "Renamed",
        ChangeKind::Copied => "Copied",
        ChangeKind::TypeChanged => "Type changed",
        ChangeKind::Untracked => "Untracked",
        ChangeKind::Conflicted => "Conflicted",
    }
}

pub fn kind_color(kind: ChangeKind, theme: &Theme) -> Hsla {
    match kind {
        ChangeKind::Added | ChangeKind::Untracked => theme.green,
        ChangeKind::Modified | ChangeKind::TypeChanged => theme.yellow,
        ChangeKind::Deleted => theme.red,
        ChangeKind::Renamed | ChangeKind::Copied => theme.cyan,
        ChangeKind::Conflicted => theme.danger,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(path: &str) -> FileChange {
        FileChange {
            path: path.into(),
            old_path: None,
            kind: ChangeKind::Modified,
            additions: Some(1),
            deletions: Some(0),
            binary: false,
            submodule: false,
        }
    }

    #[test]
    fn tree_compacts_and_collapses() {
        let files = vec![
            f("src/a/b/x.rs"),
            f("src/a/b/y.rs"),
            f("README.md"),
            f("src/z.rs"),
        ];
        let e = tree_entries(&files, &HashSet::new());
        let names: Vec<String> = e
            .iter()
            .map(|e| match e {
                FileEntry::Dir { name, depth, .. } => format!("{depth}:{name}/"),
                FileEntry::File { name, depth, .. } => format!("{depth}:{name}"),
            })
            .collect();
        assert_eq!(
            names,
            vec![
                "0:src/",
                "1:a/b/",
                "2:x.rs",
                "2:y.rs",
                "1:z.rs",
                "0:README.md"
            ]
        );
        let collapsed: HashSet<String> = ["src/a/b".to_string()].into();
        assert_eq!(tree_entries(&files, &collapsed).len(), 4);
    }
}
