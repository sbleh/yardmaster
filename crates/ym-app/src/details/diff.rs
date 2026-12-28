//! Diff viewer: converts our `FileDiff` into a unified patch and shows it
//! with gpui-component's virtualised `Diff` (unified / side-by-side, line
//! numbers, change backgrounds, hunk headers, syntax highlighting when the
//! highlighter feature is enabled).

use ym_core::{ChangeKind, DiffLineKind, FileChange, FileDiff};

/// Render `diff` as a git-style unified patch.
pub fn to_patch(diff: &FileDiff, change: Option<&FileChange>) -> String {
    let new_path = diff.path.as_str();
    let old_path = diff.old_path.as_deref().unwrap_or(new_path);
    let kind = change.map(|c| c.kind);
    let added = matches!(kind, Some(ChangeKind::Added | ChangeKind::Untracked))
        || (diff.hunks.len() == 1 && diff.hunks[0].old_lines == 0 && diff.hunks[0].old_start == 0);
    let deleted = matches!(kind, Some(ChangeKind::Deleted))
        || (diff.hunks.len() == 1 && diff.hunks[0].new_lines == 0 && diff.hunks[0].new_start == 0);
    let mut out = String::new();
    out.push_str(&format!("diff --git a/{old_path} b/{new_path}\n"));
    if added {
        out.push_str("new file mode 100644\n");
    } else if deleted {
        out.push_str("deleted file mode 100644\n");
    } else if old_path != new_path {
        out.push_str(&format!("rename from {old_path}\nrename to {new_path}\n"));
    }
    if diff.hunks.is_empty() {
        return out;
    }
    out.push_str(&if added {
        "--- /dev/null\n".to_string()
    } else {
        format!("--- a/{old_path}\n")
    });
    out.push_str(&if deleted {
        "+++ /dev/null\n".to_string()
    } else {
        format!("+++ b/{new_path}\n")
    });
    for h in &diff.hunks {
        let header = if h.header.starts_with("@@") {
            h.header.trim_end().to_string()
        } else {
            format!(
                "@@ -{},{} +{},{} @@",
                h.old_start, h.old_lines, h.new_start, h.new_lines
            )
        };
        out.push_str(&header);
        out.push('\n');
        for l in &h.lines {
            let prefix = match l.kind {
                DiffLineKind::Context => ' ',
                DiffLineKind::Added => '+',
                DiffLineKind::Removed => '-',
                DiffLineKind::NoNewline => '\\',
            };
            out.push(prefix);
            if l.kind == DiffLineKind::NoNewline {
                out.push_str(" No newline at end of file");
            } else {
                out.push_str(l.text.trim_end_matches(['\n', '\r']));
            }
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::component::diff::DiffFile;
    use ym_core::{DiffLine, Hunk};

    #[test]
    fn patch_roundtrips_through_parser() {
        let diff = FileDiff {
            path: "src/a.rs".into(),
            old_path: None,
            binary: false,
            hunks: vec![Hunk {
                header: "@@ -1,2 +1,2 @@ fn main".into(),
                old_start: 1,
                old_lines: 2,
                new_start: 1,
                new_lines: 2,
                lines: vec![
                    DiffLine {
                        kind: DiffLineKind::Context,
                        old_line: Some(1),
                        new_line: Some(1),
                        text: "a".into(),
                    },
                    DiffLine {
                        kind: DiffLineKind::Removed,
                        old_line: Some(2),
                        new_line: None,
                        text: "b".into(),
                    },
                    DiffLine {
                        kind: DiffLineKind::Added,
                        old_line: None,
                        new_line: Some(2),
                        text: "c".into(),
                    },
                ],
            }],
        };
        let patch = to_patch(&diff, None);
        let files = DiffFile::parse(&patch).expect("parses");
        assert_eq!(files.len(), 1);
    }
}
