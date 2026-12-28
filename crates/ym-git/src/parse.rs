//! Pure parsers for git's machine-readable output. No I/O here, so everything
//! is unit-testable with captured output.

use crate::cmd::{s, split_nul};
use ym_core::*;

// ---------------------------------------------------------------------------
// git log
// ---------------------------------------------------------------------------

/// `--format` for [`parse_log`]: 9 NUL-terminated fields per commit. git adds
/// a newline after each record (tformat), which ends up at the start of the
/// next record's first field and is trimmed.
pub(crate) const LOG_FORMAT: &str =
    "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%cn%x00%ce%x00%ct%x00%s%x00";
const LOG_FIELDS: usize = 9;

pub(crate) fn parse_log(out: &[u8]) -> Vec<Commit> {
    let tokens: Vec<&[u8]> = split_nul(out).collect();
    let mut commits = Vec::with_capacity(tokens.len() / LOG_FIELDS);
    for rec in tokens.as_chunks::<LOG_FIELDS>().0 {
        let id = s(rec[0]).trim().to_string();
        if id.is_empty() {
            continue;
        }
        commits.push(Commit {
            id,
            parents: s(rec[1]).split_whitespace().map(str::to_string).collect(),
            author_name: s(rec[2]),
            author_email: s(rec[3]),
            author_time: s(rec[4]).trim().parse().unwrap_or(0),
            committer_name: s(rec[5]),
            committer_email: s(rec[6]),
            committer_time: s(rec[7]).trim().parse().unwrap_or(0),
            summary: s(rec[8]),
        });
    }
    commits
}

// ---------------------------------------------------------------------------
// git for-each-ref
// ---------------------------------------------------------------------------

/// `--format` for [`parse_refs`]: one ref per line, NUL-separated fields.
pub(crate) const REF_FORMAT: &str = "--format=%(objectname)%00%(objecttype)%00%(*objectname)%00%(refname)%00%(upstream:short)%00%(upstream:track,nobracket)%00%(symref)";

/// A ref as listed by `for-each-ref`, before classification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RawRef {
    pub full_name: String,
    /// Peeled commit id.
    pub target: Oid,
    pub annotated: bool,
    pub upstream: Option<Upstream>,
    pub symref: Option<String>,
}

pub(crate) fn parse_refs(out: &[u8]) -> Vec<RawRef> {
    let text = String::from_utf8_lossy(out);
    let mut refs = Vec::new();
    for line in crate::cmd::lines(&text) {
        let f: Vec<&str> = line.split('\0').collect();
        if f.len() < 7 {
            continue;
        }
        let (obj, typ, peeled, name, up, track, symref) =
            (f[0], f[1], f[2], f[3], f[4], f[5], f[6]);
        let annotated = typ == "tag";
        let target = if annotated && !peeled.is_empty() {
            peeled
        } else {
            obj
        };
        let upstream = (!up.is_empty()).then(|| parse_track(up, track));
        refs.push(RawRef {
            full_name: name.to_string(),
            target: target.to_string(),
            annotated,
            upstream,
            symref: (!symref.is_empty()).then(|| symref.to_string()),
        });
    }
    refs
}

/// `%(upstream:track,nobracket)`: "", "gone", "ahead 1", "behind 2", "ahead 1, behind 2".
pub(crate) fn parse_track(name: &str, track: &str) -> Upstream {
    let mut u = Upstream {
        name: name.to_string(),
        ahead: 0,
        behind: 0,
        gone: false,
    };
    for part in track.split(',').map(str::trim) {
        if part == "gone" {
            u.gone = true;
        } else if let Some(n) = part.strip_prefix("ahead ") {
            u.ahead = n.trim().parse().unwrap_or(0);
        } else if let Some(n) = part.strip_prefix("behind ") {
            u.behind = n.trim().parse().unwrap_or(0);
        }
    }
    u
}

// ---------------------------------------------------------------------------
// Stashes (`git log -g refs/stash`)
// ---------------------------------------------------------------------------

pub(crate) const STASH_FORMAT: &str = "--format=%H%x00%P%x00%an%x00%ae%x00%at%x00%gs%x00";
const STASH_FIELDS: usize = 6;

pub(crate) fn parse_stashes(out: &[u8]) -> Vec<Stash> {
    let tokens: Vec<&[u8]> = split_nul(out).collect();
    let mut stashes = Vec::new();
    for rec in tokens.as_chunks::<STASH_FIELDS>().0 {
        let id = s(rec[0]).trim().to_string();
        let parents: Vec<String> = s(rec[1]).split_whitespace().map(str::to_string).collect();
        let Some(base) = parents.first().cloned() else {
            continue;
        };
        stashes.push(Stash {
            index: stashes.len(),
            id,
            base,
            untracked: parents.get(2).cloned(),
            message: s(rec[5]),
            author_name: s(rec[2]),
            author_email: s(rec[3]),
            time: s(rec[4]).trim().parse().unwrap_or(0),
        });
    }
    stashes
}

// ---------------------------------------------------------------------------
// git status --porcelain=v1 -z
// ---------------------------------------------------------------------------

pub(crate) fn parse_status(out: &[u8]) -> WorkingTreeStatus {
    let mut st = WorkingTreeStatus::default();
    let mut tokens = split_nul(out);
    while let Some(tok) = tokens.next() {
        if tok.len() < 4 {
            continue;
        }
        let x = tok[0] as char;
        let y = tok[1] as char;
        let path = s(&tok[3..]);
        let old_path = if matches!(x, 'R' | 'C') || matches!(y, 'R' | 'C') {
            tokens.next().map(s)
        } else {
            None
        };
        if x == '!' {
            continue;
        }
        if is_conflict(x, y) {
            st.conflicted += 1;
        } else if x == '?' {
            st.untracked += 1;
        } else {
            if x != ' ' {
                st.staged += 1;
            }
            if y != ' ' {
                st.unstaged += 1;
            }
        }
        st.files.push(StatusEntry {
            path,
            old_path,
            index: x,
            worktree: y,
        });
    }
    st
}

pub(crate) fn is_conflict(x: char, y: char) -> bool {
    matches!(
        (x, y),
        ('D', 'D') | ('A', 'U') | ('U', 'D') | ('U', 'A') | ('D', 'U') | ('A', 'A') | ('U', 'U')
    )
}

// ---------------------------------------------------------------------------
// git diff --raw --numstat -z
// ---------------------------------------------------------------------------

/// Parse the combined output of `git diff --raw --numstat -z -M`.
pub(crate) fn parse_raw_numstat(out: &[u8]) -> Vec<FileChange> {
    let mut files: Vec<FileChange> = Vec::new();
    let mut tokens = split_nul(out);
    while let Some(tok) = tokens.next() {
        let tok = s(tok);
        // Records after the first may begin with a newline.
        let tok = tok.trim_start_matches(['\n', '\r']);
        if let Some(raw) = tok.strip_prefix(':') {
            // ":100644 100644 <a> <b> M"
            let f: Vec<&str> = raw.split_whitespace().collect();
            if f.len() < 5 {
                continue;
            }
            let (old_mode, new_mode, status) = (f[0], f[1], f[4]);
            let letter = status.chars().next().unwrap_or('M');
            let kind = match letter {
                'A' => ChangeKind::Added,
                'D' => ChangeKind::Deleted,
                'R' => ChangeKind::Renamed,
                'C' => ChangeKind::Copied,
                'T' => ChangeKind::TypeChanged,
                'U' => ChangeKind::Conflicted,
                _ => ChangeKind::Modified,
            };
            let (old_path, path) = if matches!(letter, 'R' | 'C') {
                let old = tokens.next().map(s).unwrap_or_default();
                let new = tokens.next().map(s).unwrap_or_default();
                (Some(old), new)
            } else {
                (None, tokens.next().map(s).unwrap_or_default())
            };
            // Unmerged entries are listed once per stage by some git versions.
            if kind == ChangeKind::Conflicted && files.iter().any(|f| f.path == path) {
                continue;
            }
            files.push(FileChange {
                path,
                old_path,
                kind,
                additions: None,
                deletions: None,
                binary: false,
                submodule: old_mode == "160000" || new_mode == "160000",
            });
        } else {
            // "adds\tdels\tpath" or "adds\tdels\t" followed by old, new tokens.
            let mut parts = tok.splitn(3, '\t');
            let adds = parts.next().unwrap_or("");
            let dels = parts.next().unwrap_or("");
            let rest = parts.next().unwrap_or("");
            let path = if rest.is_empty() {
                let _old = tokens.next();
                tokens.next().map(s).unwrap_or_default()
            } else {
                rest.to_string()
            };
            if let Some(f) = files.iter_mut().find(|f| f.path == path) {
                if adds == "-" && dels == "-" {
                    f.binary = !f.submodule;
                } else {
                    f.additions = adds.parse().ok();
                    f.deletions = dels.parse().ok();
                }
            }
        }
    }
    files
}

// ---------------------------------------------------------------------------
// Unified diff
// ---------------------------------------------------------------------------

/// Parse the unified diff of a single file (`git diff -- <path>`).
pub(crate) fn parse_unified_diff(out: &[u8], path: &str) -> FileDiff {
    let text = String::from_utf8_lossy(out);
    let mut diff = FileDiff {
        path: path.to_string(),
        old_path: None,
        binary: false,
        hunks: Vec::new(),
    };
    let mut old_left = 0u32;
    let mut new_left = 0u32;
    let mut old_no = 0u32;
    let mut new_no = 0u32;
    let mut seen_header = false;
    for raw_line in text.split('\n') {
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let in_hunk = !diff.hunks.is_empty() && (old_left > 0 || new_left > 0);
        if in_hunk {
            let (kind, text) = match line.as_bytes().first() {
                Some(b' ') => (DiffLineKind::Context, &line[1..]),
                Some(b'+') => (DiffLineKind::Added, &line[1..]),
                Some(b'-') => (DiffLineKind::Removed, &line[1..]),
                Some(b'\\') => (DiffLineKind::NoNewline, line),
                // Empty context lines may lose their leading space in transit.
                None => (DiffLineKind::Context, ""),
                _ => (DiffLineKind::Context, line),
            };
            let hunk = diff.hunks.last_mut().expect("in_hunk implies a hunk");
            let (o, n) = match kind {
                DiffLineKind::Context => {
                    old_left = old_left.saturating_sub(1);
                    new_left = new_left.saturating_sub(1);
                    old_no += 1;
                    new_no += 1;
                    (Some(old_no - 1), Some(new_no - 1))
                }
                DiffLineKind::Added => {
                    new_left = new_left.saturating_sub(1);
                    new_no += 1;
                    (None, Some(new_no - 1))
                }
                DiffLineKind::Removed => {
                    old_left = old_left.saturating_sub(1);
                    old_no += 1;
                    (Some(old_no - 1), None)
                }
                DiffLineKind::NoNewline => (None, None),
            };
            hunk.lines.push(DiffLine {
                kind,
                old_line: o,
                new_line: n,
                text: text.to_string(),
            });
            continue;
        }
        if line.starts_with('\\') {
            // "\ No newline at end of file" right after the last line of a hunk.
            if let Some(h) = diff.hunks.last_mut() {
                h.lines.push(DiffLine {
                    kind: DiffLineKind::NoNewline,
                    old_line: None,
                    new_line: None,
                    text: line.to_string(),
                });
            }
            continue;
        }
        if line.starts_with("diff --git ") || line.starts_with("diff --cc ") {
            if seen_header {
                // Only the first file is of interest.
                break;
            }
            seen_header = true;
        } else if let Some(old) = line.strip_prefix("rename from ") {
            diff.old_path = Some(old.to_string());
        } else if line.starts_with("Binary files ") || line == "GIT binary patch" {
            diff.binary = true;
        } else if let Some(h) = parse_hunk_header(line) {
            old_left = h.old_lines;
            new_left = h.new_lines;
            old_no = h.old_start;
            new_no = h.new_start;
            diff.hunks.push(h);
        }
    }
    diff
}

/// `@@ -a[,b] +c[,d] @@ section`
pub(crate) fn parse_hunk_header(line: &str) -> Option<Hunk> {
    let rest = line.strip_prefix("@@ -")?;
    let end = rest.find(" @@")?;
    let ranges = &rest[..end];
    let (old, new) = ranges.split_once(" +")?;
    let range = |r: &str| -> Option<(u32, u32)> {
        match r.split_once(',') {
            Some((a, b)) => Some((a.parse().ok()?, b.parse().ok()?)),
            None => Some((r.parse().ok()?, 1)),
        }
    };
    let (old_start, old_lines) = range(old)?;
    let (new_start, new_lines) = range(new)?;
    Some(Hunk {
        header: line.to_string(),
        old_start,
        old_lines,
        new_start,
        new_lines,
        lines: Vec::new(),
    })
}

/// A diff that adds the whole `content` as a new file (untracked files).
pub(crate) fn added_file_diff(path: &str, content: &[u8]) -> FileDiff {
    let mut diff = FileDiff {
        path: path.to_string(),
        old_path: None,
        binary: false,
        hunks: Vec::new(),
    };
    if is_binary(content) {
        diff.binary = true;
        return diff;
    }
    let text = String::from_utf8_lossy(content);
    if text.is_empty() {
        return diff;
    }
    let no_newline = !text.ends_with('\n');
    let body: Vec<&str> = text
        .strip_suffix('\n')
        .unwrap_or(&text)
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let n = body.len() as u32;
    let mut lines: Vec<DiffLine> = body
        .iter()
        .enumerate()
        .map(|(i, l)| DiffLine {
            kind: DiffLineKind::Added,
            old_line: None,
            new_line: Some(i as u32 + 1),
            text: l.to_string(),
        })
        .collect();
    if no_newline {
        lines.push(DiffLine {
            kind: DiffLineKind::NoNewline,
            old_line: None,
            new_line: None,
            text: "\\ No newline at end of file".to_string(),
        });
    }
    diff.hunks.push(Hunk {
        header: format!("@@ -0,0 +1,{n} @@"),
        old_start: 0,
        old_lines: 0,
        new_start: 1,
        new_lines: n,
        lines,
    });
    diff
}

/// git's heuristic: a NUL byte in the first 8000 bytes means binary.
pub(crate) fn is_binary(content: &[u8]) -> bool {
    content[..content.len().min(8000)].contains(&0)
}

/// Number of lines git's numstat would report for a new file.
pub(crate) fn count_lines(content: &[u8]) -> u32 {
    if content.is_empty() {
        return 0;
    }
    let n = content.iter().filter(|b| **b == b'\n').count() as u32;
    if content.ends_with(b"\n") { n } else { n + 1 }
}

// ---------------------------------------------------------------------------
// Fetch progress
// ---------------------------------------------------------------------------

/// One parsed line of `git fetch --progress` stderr.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum ProgressLine {
    /// "Fetching origin" (multi-remote fetch switches to a new remote).
    Remote(String),
    /// "Receiving objects:  45% (45/100), 1.00 MiB | 2.00 MiB/s"
    Phase {
        phase: String,
        fraction: Option<f32>,
    },
}

/// Parse one stderr segment (already split on `\r` / `\n`).
pub(crate) fn parse_progress_line(line: &str) -> Option<ProgressLine> {
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    if let Some(r) = line.strip_prefix("Fetching ") {
        let r = r.trim();
        if !r.is_empty() && !r.contains(' ') {
            return Some(ProgressLine::Remote(r.to_string()));
        }
    }
    let line = line.strip_prefix("remote:").map(str::trim).unwrap_or(line);
    let (phase, rest) = line.split_once(':')?;
    let phase = phase.trim();
    // Phases are short words ("Receiving objects", "Resolving deltas", ...),
    // which filters out errors like "fatal: ..." and URLs.
    if phase.is_empty()
        || phase.len() > 40
        || phase.contains('/')
        || matches!(
            phase,
            "fatal" | "error" | "warning" | "hint" | "From" | "To"
        )
    {
        return None;
    }
    let fraction = rest.split_whitespace().find_map(|w| {
        let pct = w.strip_suffix('%')?;
        let v: f32 = pct.parse().ok()?;
        Some((v / 100.0).clamp(0.0, 1.0))
    });
    if fraction.is_none() && !rest.trim_start().starts_with(|c: char| c.is_ascii_digit()) {
        // "Enumerating objects: 5, done." has a count; other text lines are
        // not progress.
        if !rest.contains("done") {
            return None;
        }
    }
    Some(ProgressLine::Phase {
        phase: phase.to_string(),
        fraction,
    })
}

/// Split a stderr chunk stream into progress segments (`\r` or `\n` terminated).
#[derive(Default)]
pub(crate) struct SegmentSplitter {
    buf: Vec<u8>,
}

impl SegmentSplitter {
    pub(crate) fn push(&mut self, chunk: &[u8], mut on_segment: impl FnMut(&str)) {
        for &b in chunk {
            if b == b'\r' || b == b'\n' {
                if !self.buf.is_empty() {
                    on_segment(&String::from_utf8_lossy(&self.buf));
                    self.buf.clear();
                }
            } else {
                self.buf.push(b);
            }
        }
    }

    pub(crate) fn finish(&mut self, mut on_segment: impl FnMut(&str)) {
        if !self.buf.is_empty() {
            on_segment(&String::from_utf8_lossy(&self.buf));
            self.buf.clear();
        }
    }
}

// ---------------------------------------------------------------------------
// .gitmodules (via `git config -z --file .gitmodules --list`)
// ---------------------------------------------------------------------------

/// (name, path, url) per submodule section, in file order.
pub(crate) fn parse_gitmodules_config(out: &[u8]) -> Vec<(String, String, Option<String>)> {
    let mut subs: Vec<(String, Option<String>, Option<String>)> = Vec::new();
    for tok in split_nul(out) {
        let tok = s(tok);
        let (key, value) = tok.split_once('\n').unwrap_or((tok.as_str(), ""));
        let Some(rest) = key.strip_prefix("submodule.") else {
            continue;
        };
        let Some((name, var)) = rest.rsplit_once('.') else {
            continue;
        };
        let idx = match subs.iter().position(|(n, _, _)| n == name) {
            Some(i) => i,
            None => {
                subs.push((name.to_string(), None, None));
                subs.len() - 1
            }
        };
        match var {
            "path" => subs[idx].1 = Some(value.to_string()),
            "url" => subs[idx].2 = Some(value.to_string()),
            _ => {}
        }
    }
    subs.into_iter()
        .filter_map(|(n, p, u)| Some((n, p?, u)))
        .collect()
}

/// `git config -z --get-regexp ^remote\.` → remotes in config order.
pub(crate) fn parse_remotes_config(out: &[u8]) -> Vec<Remote> {
    let mut remotes: Vec<Remote> = Vec::new();
    for tok in split_nul(out) {
        let tok = s(tok);
        let (key, value) = tok.split_once('\n').unwrap_or((tok.as_str(), ""));
        let Some(rest) = key.strip_prefix("remote.") else {
            continue;
        };
        let Some((name, var)) = rest.rsplit_once('.') else {
            continue;
        };
        let idx = match remotes.iter().position(|r| r.name == name) {
            Some(i) => i,
            None => {
                remotes.push(Remote {
                    name: name.to_string(),
                    fetch_url: None,
                    push_url: None,
                });
                remotes.len() - 1
            }
        };
        let r = &mut remotes[idx];
        match var {
            "url" if r.fetch_url.is_none() => r.fetch_url = Some(value.to_string()),
            "pushurl" if r.push_url.is_none() => r.push_url = Some(value.to_string()),
            _ => {}
        }
    }
    // Remotes defined only by unrelated keys (e.g. `remote.pushDefault`) are
    // not remotes.
    remotes.retain(|r| r.fetch_url.is_some() || r.push_url.is_some());
    remotes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_records() {
        let out = b"aaa\0p1 p2\0A\0a@x\x001\0C\0c@x\x002\0subj\0\nbbb\0\0B\0b@x\x003\0C\0c@x\x004\0two\0\n";
        let c = parse_log(out);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].parents, vec!["p1", "p2"]);
        assert_eq!(c[1].id, "bbb");
        assert!(c[1].parents.is_empty());
        assert_eq!(c[1].committer_time, 4);
    }

    #[test]
    fn track() {
        let u = parse_track("origin/main", "ahead 1, behind 22");
        assert_eq!((u.ahead, u.behind, u.gone), (1, 22, false));
        assert!(parse_track("origin/x", "gone").gone);
    }

    #[test]
    fn status_porcelain() {
        let out = b"M  a\0 M b\0R  new\0old\0?? u\0UU c\0";
        let st = parse_status(out);
        assert_eq!(
            (st.staged, st.unstaged, st.untracked, st.conflicted),
            (2, 1, 1, 1)
        );
        assert_eq!(st.files[2].old_path.as_deref(), Some("old"));
    }

    #[test]
    fn raw_numstat() {
        let out = b":100644 100644 a b M\0f.txt\0:100644 100644 a b R090\0old.txt\0new.txt\0:000000 100644 0 b A\0bin\0:160000 160000 a b M\0sub\0\
3\t1\tf.txt\0\
1\t0\t\0old.txt\0new.txt\0-\t-\tbin\0\
1\t1\tsub\0";
        let f = parse_raw_numstat(out);
        assert_eq!(f.len(), 4);
        assert_eq!((f[0].additions, f[0].deletions), (Some(3), Some(1)));
        assert_eq!(f[1].kind, ChangeKind::Renamed);
        assert_eq!(f[1].old_path.as_deref(), Some("old.txt"));
        assert_eq!(f[1].additions, Some(1));
        assert!(f[2].binary);
        assert!(f[3].submodule && !f[3].binary);
    }

    #[test]
    fn unified() {
        let out = b"diff --git a/f b/f\r\nindex 1..2 100644\r\n--- a/f\r\n+++ b/f\r\n@@ -1,3 +1,3 @@ fn x\r\n a\r\n-b\r\n+B\r\n c\r\n\\ No newline at end of file\r\n";
        let d = parse_unified_diff(out, "f");
        assert_eq!(d.hunks.len(), 1);
        let l = &d.hunks[0].lines;
        assert_eq!(l.len(), 5);
        assert_eq!(l[1].kind, DiffLineKind::Removed);
        assert_eq!(l[1].old_line, Some(2));
        assert_eq!(l[2].new_line, Some(2));
        assert_eq!(l[2].text, "B");
        assert_eq!(l[3].old_line, Some(3));
        assert_eq!(l[4].kind, DiffLineKind::NoNewline);
    }

    #[test]
    fn unified_dashes_in_content() {
        // A removed line "-- x" looks like a "--- " header; counts protect it.
        let out = b"diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2 +1,1 @@\n--- x\n keep\n";
        let d = parse_unified_diff(out, "f");
        assert_eq!(d.hunks[0].lines.len(), 2);
        assert_eq!(d.hunks[0].lines[0].text, "-- x");
    }

    #[test]
    fn hunk_header_single_line() {
        let h = parse_hunk_header("@@ -0,0 +1 @@").unwrap();
        assert_eq!(
            (h.old_start, h.old_lines, h.new_start, h.new_lines),
            (0, 0, 1, 1)
        );
    }

    #[test]
    fn progress_parsing() {
        let stderr = b"Fetching origin\nremote: Enumerating objects: 5, done.\nremote: Counting objects:  20% (1/5)\rremote: Counting objects: 100% (5/5), done.\nReceiving objects:  45% (45/100), 1.00 MiB | 2.00 MiB/s\rReceiving objects: 100% (100/100), done.\nResolving deltas:   0% (0/3)\rResolving deltas: 100% (3/3), done.\nFrom ../remote\n * [new branch]      main       -> origin/main\nFetching upstream\n";
        let mut sp = SegmentSplitter::default();
        let mut parsed = Vec::new();
        sp.push(&stderr[..40], |l| parsed.extend(parse_progress_line(l)));
        sp.push(&stderr[40..], |l| parsed.extend(parse_progress_line(l)));
        sp.finish(|l| parsed.extend(parse_progress_line(l)));
        assert_eq!(parsed[0], ProgressLine::Remote("origin".into()));
        assert!(parsed.contains(&ProgressLine::Phase {
            phase: "Receiving objects".into(),
            fraction: Some(0.45)
        }));
        assert!(parsed.contains(&ProgressLine::Phase {
            phase: "Counting objects".into(),
            fraction: Some(0.2)
        }));
        assert_eq!(
            parsed.last(),
            Some(&ProgressLine::Remote("upstream".into()))
        );
        assert!(
            !parsed
                .iter()
                .any(|p| matches!(p, ProgressLine::Phase { phase, .. } if phase.contains("From")))
        );
    }

    #[test]
    fn gitmodules() {
        let out = b"submodule.libs/ui.path\nlibs/ui\0submodule.libs/ui.url\n../lib-ui\0submodule.x.url\nu\0";
        let s = parse_gitmodules_config(out);
        assert_eq!(
            s,
            vec![("libs/ui".into(), "libs/ui".into(), Some("../lib-ui".into()))]
        );
    }

    #[test]
    fn added_file() {
        let d = added_file_diff("f", b"a\r\nb");
        assert_eq!(d.hunks[0].new_lines, 2);
        assert_eq!(d.hunks[0].lines[0].text, "a");
        assert_eq!(d.hunks[0].lines[2].kind, DiffLineKind::NoNewline);
        assert!(added_file_diff("b", b"a\0b").binary);
        assert_eq!(count_lines(b"a\nb"), 2);
    }
}
