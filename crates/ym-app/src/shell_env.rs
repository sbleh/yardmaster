//! Inherit `PATH` from the user's login shell when launched from Finder/Dock.
//!
//! GUI apps on macOS start with a minimal `PATH` (`/usr/bin:/bin:/usr/sbin:/sbin`).
//! Because every git command runs the user's `git`, that would skip Homebrew's
//! git and break hooks or credential helpers that need `node`, `gh`, `git-lfs`,
//! … Terminal launches already have the right environment and are left alone.

use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Must run before any other thread is started (it mutates the environment).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn import_login_shell_path() {
    // Launched from a terminal: environment is already complete.
    if std::env::var_os("TERM").is_some() {
        return;
    }
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/zsh".into());
    match login_shell_path(&shell, Duration::from_secs(3)) {
        Some(path) if !path.is_empty() => {
            // SAFETY: called at the very start of `main`, before any threads exist.
            unsafe { std::env::set_var("PATH", path) };
        }
        _ => log::warn!("could not read PATH from login shell {shell}; using the default PATH"),
    }
}

fn login_shell_path(shell: &str, timeout: Duration) -> Option<String> {
    const MARKER: &str = "__GG_PATH__";
    let mut child = Command::new(shell)
        .args([
            "-l",
            "-c",
            &format!("printf '{MARKER}%s{MARKER}' \"$PATH\""),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < timeout => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let mut out = String::new();
    child.stdout?.read_to_string(&mut out).ok()?;
    // Profiles may print banners; take what is between the markers.
    let rest = &out[out.find(MARKER)? + MARKER.len()..];
    Some(rest[..rest.find(MARKER)?].to_string())
}

#[cfg(all(test, unix))]
mod tests {
    #[::core::prelude::v1::test]
    fn reads_path_from_shell() {
        let path = super::login_shell_path("/bin/sh", std::time::Duration::from_secs(5)).unwrap();
        assert!(path.contains("/usr/bin") || path.contains("/bin"), "{path}");
    }
}
