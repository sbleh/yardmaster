//! Debounced file watching for one repository.
//!
//! Reports a change when anything relevant changes: `.git/HEAD`, `.git/index`,
//! `.git/config`, refs (loose + packed), `FETCH_HEAD`, stash, or any work tree
//! file not ignored by the default rules. Events are debounced (default 750 ms)
//! and suppressed while the app runs its own git action (see [`RepoWatcher::mute`]).
//!
//! Classification:
//! * git directory: `HEAD`, `index`, `config`, `packed-refs`, `FETCH_HEAD`,
//!   `ORIG_HEAD`, `MERGE_HEAD`, `CHERRY_PICK_HEAD`, `REVERT_HEAD`, `BISECT_LOG`,
//!   `refs/**` (incl. `refs/stash`), `rebase-merge/**`, `rebase-apply/**`,
//!   `sequencer/**` → [`ChangeKind::Repository`]. Everything else (`objects/`,
//!   `logs/`, `modules/`, `*.lock`, …) is ignored.
//! * work tree: any path that is not inside a `.git` directory (submodule
//!   internals) and not ignored by `.gitignore` files, `.git/info/exclude` or
//!   the global excludes file → [`ChangeKind::WorkTree`].
//!
//! Worktrees and submodules whose `.git` is a file (a `gitdir:` pointer) are
//! handled by also watching the real git directory.

use ignore::gitignore::{Gitignore, GitignoreBuilder};
use notify::{EventKind, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChangeKind {
    /// Only work tree files changed: refresh the uncommitted row / status.
    WorkTree,
    /// Refs, HEAD, index or config changed: reload the snapshot.
    Repository,
}

pub struct RepoWatcher {
    // Dropping the notify watcher closes the event channel, which ends the
    // debounce thread.
    _watcher: Arc<Mutex<notify::RecommendedWatcher>>,
    mute: Arc<MuteState>,
}

/// While alive, events are suppressed; for `grace` after drop they still are.
pub struct MuteGuard {
    state: Arc<MuteState>,
    grace: Duration,
}

#[derive(Default)]
struct MuteState {
    inner: Mutex<MuteInner>,
}

#[derive(Default)]
struct MuteInner {
    active: usize,
    until: Option<Instant>,
}

impl MuteState {
    fn is_muted(&self, now: Instant) -> bool {
        let m = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        m.active > 0 || m.until.is_some_and(|u| now < u)
    }
}

impl Drop for MuteGuard {
    fn drop(&mut self) {
        let mut m = self.state.inner.lock().unwrap_or_else(|e| e.into_inner());
        m.active = m.active.saturating_sub(1);
        let until = Instant::now() + self.grace;
        m.until = Some(m.until.map_or(until, |u| u.max(until)));
    }
}

impl RepoWatcher {
    /// `on_change` is called on a watcher thread.
    pub fn new(
        root: &Path,
        debounce: Duration,
        on_change: Box<dyn Fn(ChangeKind) + Send + Sync>,
    ) -> crate::Result<RepoWatcher> {
        let repo = crate::Repo::open(root)?;
        let classifier = Classifier::new(
            normalize(repo.root()),
            normalize(repo.git_dir()),
            normalize(repo.common_dir()),
        );
        let (tx, rx) = mpsc::channel::<notify::Result<notify::Event>>();
        let mut watcher = notify::recommended_watcher(tx).map_err(to_error)?;
        add_watches(&mut watcher, &classifier)?;
        let watcher = Arc::new(Mutex::new(watcher));
        let weak = Arc::downgrade(&watcher);
        let mute = Arc::new(MuteState::default());
        let mute2 = mute.clone();
        std::thread::Builder::new()
            .name("ym-git-watcher".into())
            .spawn(move || debounce_loop(rx, classifier, weak, debounce, mute2, on_change))?;
        Ok(RepoWatcher {
            _watcher: watcher,
            mute,
        })
    }

    pub fn mute(&self, grace: Duration) -> MuteGuard {
        self.mute
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .active += 1;
        MuteGuard {
            state: self.mute.clone(),
            grace,
        }
    }
}

/// Backends with one kernel watch per directory (inotify): watching the
/// whole tree recursively would also watch ignored trees like `target/` or
/// `node_modules/`, which can exhaust the watch limit. There we watch each
/// non-ignored directory individually and the git dir selectively.
const PER_DIRECTORY_WATCHES: bool = cfg!(any(target_os = "linux", target_os = "android"));

fn add_watches(w: &mut notify::RecommendedWatcher, c: &Classifier) -> crate::Result<()> {
    if PER_DIRECTORY_WATCHES {
        add_tree(w, &c.root);
        // Top level files of the git dirs (HEAD, index, config, packed-refs,
        // FETCH_HEAD, MERGE_HEAD, rebase dirs appearing, ...) plus the refs.
        w.watch(&c.git_dir, RecursiveMode::NonRecursive)
            .map_err(to_error)?;
        if c.common_dir != c.git_dir {
            w.watch(&c.common_dir, RecursiveMode::NonRecursive)
                .map_err(to_error)?;
        }
        for sub in ["refs", "reftable"] {
            let p = c.common_dir.join(sub);
            if p.is_dir() {
                w.watch(&p, RecursiveMode::Recursive).map_err(to_error)?;
            }
        }
        return Ok(());
    }
    w.watch(&c.root, RecursiveMode::Recursive)
        .map_err(to_error)?;
    // Linked worktrees / submodules keep their git dir elsewhere. The common
    // dir holds the shared refs; it usually contains the git dir.
    let outside = |p: &Path| !p.starts_with(&c.root);
    if outside(&c.common_dir) {
        w.watch(&c.common_dir, RecursiveMode::Recursive)
            .map_err(to_error)?;
    }
    if outside(&c.git_dir) && !c.git_dir.starts_with(&c.common_dir) {
        w.watch(&c.git_dir, RecursiveMode::Recursive)
            .map_err(to_error)?;
    }
    Ok(())
}

/// Watch `dir` and every non-ignored directory below it (per-directory mode).
fn add_tree(w: &mut notify::RecommendedWatcher, dir: &Path) {
    let walk = ignore::WalkBuilder::new(dir)
        .hidden(false)
        .parents(true)
        .git_ignore(true)
        .git_exclude(true)
        .git_global(true)
        .require_git(false)
        .follow_links(false)
        .filter_entry(|e| e.file_name() != ".git")
        .build();
    for entry in walk.flatten() {
        if entry.file_type().is_some_and(|t| t.is_dir())
            && let Err(e) = w.watch(entry.path(), RecursiveMode::NonRecursive)
        {
            log::debug!("cannot watch {}: {e}", entry.path().display());
        }
    }
}

fn to_error(e: notify::Error) -> crate::Error {
    crate::Error::Other(format!("file watcher: {e}"))
}

/// Resolve symlinks (e.g. macOS `/var` → `/private/var`) so paths compare
/// equal to what the OS reports. Windows paths are kept as-is to avoid the
/// `\\?\` prefix.
fn normalize(p: &Path) -> PathBuf {
    if cfg!(windows) {
        p.to_path_buf()
    } else {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    }
}

fn debounce_loop(
    rx: mpsc::Receiver<notify::Result<notify::Event>>,
    mut classifier: Classifier,
    watcher: std::sync::Weak<Mutex<notify::RecommendedWatcher>>,
    debounce: Duration,
    mute: Arc<MuteState>,
    on_change: Box<dyn Fn(ChangeKind) + Send + Sync>,
) {
    let mut pending: Option<ChangeKind> = None;
    let mut last = Instant::now();
    loop {
        let event = if pending.is_some() {
            let wait = (last + debounce).saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(e) => Some(e),
                Err(_) => return,
            }
        };
        match event {
            Some(Ok(ev)) => {
                if matches!(ev.kind, EventKind::Access(_)) {
                    continue;
                }
                let now = Instant::now();
                let kind = ev.paths.iter().filter_map(|p| classifier.classify(p)).max();
                // New, non-ignored directories need their own watches.
                if PER_DIRECTORY_WATCHES
                    && matches!(ev.kind, EventKind::Create(_) | EventKind::Modify(_))
                    && kind == Some(ChangeKind::WorkTree)
                {
                    for p in ev.paths.iter().filter(|p| p.is_dir()) {
                        let Some(w) = watcher.upgrade() else { return };
                        let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
                        add_tree(&mut w, p);
                    }
                }
                if let Some(kind) = kind {
                    if mute.is_muted(now) {
                        continue;
                    }
                    pending = Some(pending.map_or(kind, |p| p.max(kind)));
                    last = now;
                }
            }
            Some(Err(e)) => log::debug!("watcher error: {e}"),
            None => {
                // Quiet for `debounce`: deliver.
                if let Some(kind) = pending.take()
                    && !mute.is_muted(Instant::now())
                {
                    on_change(kind);
                }
            }
        }
    }
}

/// Decides whether a path matters, and how.
struct Classifier {
    root: PathBuf,
    git_dir: PathBuf,
    common_dir: PathBuf,
    /// `.gitignore` matcher per directory (None = no `.gitignore` there).
    ignores: HashMap<PathBuf, Option<Gitignore>>,
    /// `.git/info/exclude` (rooted at the work tree).
    exclude: Option<Gitignore>,
    global: Option<Gitignore>,
}

impl Classifier {
    fn new(root: PathBuf, git_dir: PathBuf, common_dir: PathBuf) -> Self {
        let global = {
            let (g, err) = GitignoreBuilder::new(&root).build_global();
            if let Some(e) = err {
                log::debug!("global gitignore: {e}");
            }
            (!g.is_empty()).then_some(g)
        };
        let mut c = Classifier {
            root,
            git_dir,
            common_dir,
            ignores: HashMap::new(),
            exclude: None,
            global,
        };
        c.load_exclude();
        c
    }

    fn load_exclude(&mut self) {
        let path = self.common_dir.join("info").join("exclude");
        self.exclude = load_ignore_file(&self.root, &path);
    }

    fn classify(&mut self, path: &Path) -> Option<ChangeKind> {
        if let Ok(rel) = path.strip_prefix(&self.git_dir) {
            return self.classify_git(rel);
        }
        if let Ok(rel) = path.strip_prefix(&self.common_dir) {
            return self.classify_git(rel);
        }
        let rel = path.strip_prefix(&self.root).ok()?;
        if rel.as_os_str().is_empty() {
            return None;
        }
        // Inside a `.git` (a submodule's, or ours when it is a gitdir file).
        if rel.components().any(|c| c.as_os_str() == ".git") {
            return None;
        }
        if rel.file_name().is_some_and(|n| n == ".gitignore") {
            if let Some(dir) = path.parent() {
                self.ignores.remove(dir);
            }
            return Some(ChangeKind::WorkTree);
        }
        if self.is_ignored(path) {
            None
        } else {
            Some(ChangeKind::WorkTree)
        }
    }

    fn classify_git(&mut self, rel: &Path) -> Option<ChangeKind> {
        let mut comps = rel.components();
        let first = comps.next()?.as_os_str().to_str()?;
        if rel
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.ends_with(".lock"))
        {
            return None;
        }
        match first {
            "HEAD" | "index" | "config" | "packed-refs" | "FETCH_HEAD" | "ORIG_HEAD"
            | "MERGE_HEAD" | "CHERRY_PICK_HEAD" | "REVERT_HEAD" | "BISECT_LOG" | "refs"
            | "rebase-merge" | "rebase-apply" | "sequencer" | "reftable" => {
                Some(ChangeKind::Repository)
            }
            "info" => {
                if rel.ends_with("info/exclude") {
                    self.load_exclude();
                    return Some(ChangeKind::WorkTree);
                }
                None
            }
            _ => None,
        }
    }

    fn is_ignored(&mut self, path: &Path) -> bool {
        let is_dir = path.is_dir();
        // Deepest .gitignore first; the first one with an opinion wins.
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut cur = path.parent();
        while let Some(d) = cur {
            if !d.starts_with(&self.root) {
                break;
            }
            dirs.push(d.to_path_buf());
            if d == self.root {
                break;
            }
            cur = d.parent();
        }
        for d in dirs {
            let m = self
                .ignores
                .entry(d.clone())
                .or_insert_with(|| load_ignore_file(&d, &d.join(".gitignore")));
            if let Some(m) = m {
                let r = m.matched_path_or_any_parents(path, is_dir);
                if r.is_ignore() {
                    return true;
                }
                if r.is_whitelist() {
                    return false;
                }
            }
        }
        for m in [&self.exclude, &self.global].into_iter().flatten() {
            let r = m.matched_path_or_any_parents(path, is_dir);
            if r.is_ignore() {
                return true;
            }
            if r.is_whitelist() {
                return false;
            }
        }
        false
    }
}

fn load_ignore_file(root: &Path, file: &Path) -> Option<Gitignore> {
    if !file.is_file() {
        return None;
    }
    let mut b = GitignoreBuilder::new(root);
    if let Some(e) = b.add(file) {
        log::debug!("{}: {e}", file.display());
    }
    b.build().ok().filter(|g| !g.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_git_paths() {
        let mut c = Classifier::new("/r".into(), "/r/.git".into(), "/r/.git".into());
        let k = |c: &mut Classifier, p: &str| c.classify(Path::new(p));
        assert_eq!(k(&mut c, "/r/.git/HEAD"), Some(ChangeKind::Repository));
        assert_eq!(
            k(&mut c, "/r/.git/refs/heads/main"),
            Some(ChangeKind::Repository)
        );
        assert_eq!(
            k(&mut c, "/r/.git/refs/stash"),
            Some(ChangeKind::Repository)
        );
        assert_eq!(k(&mut c, "/r/.git/index.lock"), None);
        assert_eq!(k(&mut c, "/r/.git/refs/heads/main.lock"), None);
        assert_eq!(k(&mut c, "/r/.git/objects/ab/cdef"), None);
        assert_eq!(k(&mut c, "/r/.git/logs/HEAD"), None);
        assert_eq!(k(&mut c, "/r/src/main.rs"), Some(ChangeKind::WorkTree));
        assert_eq!(k(&mut c, "/r/sub/.git/index"), None);
        assert_eq!(k(&mut c, "/elsewhere/x"), None);
    }
}
