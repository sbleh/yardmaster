//! Helpers to build throw-away repositories with the real git binary.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

static ENV: Once = Once::new();

/// Isolate git from the developer's configuration (once per test binary).
pub fn isolate_env() {
    ENV.call_once(|| {
        let dir = std::env::temp_dir().join(format!("ym-git-test-home-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = dir.join("gitconfig");
        std::fs::write(
            &cfg,
            "[user]\n\tname = Test User\n\temail = test@example.com\n\
             [init]\n\tdefaultBranch = main\n\
             [protocol \"file\"]\n\tallow = always\n\
             [advice]\n\tdetachedHead = false\n\
             [commit]\n\tgpgsign = false\n\
             [tag]\n\tgpgsign = false\n",
        )
        .unwrap();
        // SAFETY: called once, before any test thread spawns git processes
        // through this module (every test calls `isolate_env` first).
        unsafe {
            std::env::set_var("GIT_CONFIG_GLOBAL", &cfg);
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            std::env::set_var("HOME", &dir);
            std::env::remove_var("GIT_DIR");
            std::env::remove_var("GIT_WORK_TREE");
        }
    });
}

pub struct TestRepo {
    _tmp: Option<tempfile::TempDir>,
    pub path: PathBuf,
    time: std::cell::Cell<i64>,
}

impl TestRepo {
    /// `git init` in a fresh temp dir.
    pub fn new() -> TestRepo {
        isolate_env();
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("repo");
        std::fs::create_dir_all(&path).unwrap();
        let r = TestRepo {
            _tmp: Some(tmp),
            path,
            time: std::cell::Cell::new(1_700_000_000),
        };
        r.git(&["init", "-q", "-b", "main"]);
        r
    }

    /// A repo at `path` (not owned; for clones / second repos in the same tempdir).
    pub fn at(path: &Path) -> TestRepo {
        TestRepo {
            _tmp: None,
            path: path.to_path_buf(),
            time: std::cell::Cell::new(1_700_100_000),
        }
    }

    /// Run git, panic on failure, return stdout.
    pub fn git(&self, args: &[&str]) -> String {
        let t = self.time.get().to_string();
        let out = Command::new("git")
            .args(args)
            .current_dir(&self.path)
            .env("GIT_AUTHOR_DATE", format!("{t} +0000"))
            .env("GIT_COMMITTER_DATE", format!("{t} +0000"))
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?} failed: {}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// Run git, return success flag.
    pub fn git_ok(&self, args: &[&str]) -> bool {
        Command::new("git")
            .args(args)
            .current_dir(&self.path)
            .output()
            .unwrap()
            .status
            .success()
    }

    pub fn write(&self, file: &str, content: &str) {
        self.write_bytes(file, content.as_bytes());
    }

    pub fn write_bytes(&self, file: &str, content: &[u8]) {
        let p = self.path.join(file);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(p, content).unwrap();
    }

    /// Stage `file` with `content` and commit; returns the commit id.
    pub fn commit_file(&self, file: &str, content: &str, msg: &str) -> String {
        self.write(file, content);
        self.git(&["add", "--", file]);
        self.commit(msg)
    }

    pub fn commit(&self, msg: &str) -> String {
        self.time.set(self.time.get() + 60);
        self.git(&["commit", "-q", "--allow-empty", "-m", msg]);
        self.rev("HEAD")
    }

    pub fn rev(&self, r: &str) -> String {
        self.git(&["rev-parse", r]).trim().to_string()
    }

    pub fn open(&self) -> ym_git::Repo {
        ym_git::Repo::open(&self.path).unwrap()
    }

    pub fn snapshot(&self) -> ym_core::RepoSnapshot {
        self.open().load_snapshot(&Default::default()).unwrap()
    }
}
