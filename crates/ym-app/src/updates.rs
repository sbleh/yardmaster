//! Updates.
//!
//! * macOS release builds carry [Sparkle](https://sparkle-project.org) in
//!   `Contents/Frameworks`. It checks the signed appcast of the latest GitHub
//!   release, downloads the new version, verifies its EdDSA signature against
//!   the public key in Info.plist (and the Apple code signature), installs it
//!   and relaunches the app.
//! * Everything else (Homebrew, Linux, Windows, copies built from source) asks the GitHub API
//!   for the latest release and shows a notification with a link.
//!
//! Both honour Settings → Appearance → "Check for updates automatically".

use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::notification::Notification;
use gpui_kit::*;

use crate::settings::Settings;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/sbleh/yardmaster/releases/latest";
const RELEASES: &str = "https://github.com/sbleh/yardmaster/releases";
const INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

/// Marks update notifications so a new one replaces the last.
struct UpdateNote;

/// Start automatic checks for the window.
pub fn init(window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    if !from_homebrew() && sparkle::start(Settings::get(cx).updates.check_automatically) {
        cx.observe_global::<Settings>(|cx| {
            sparkle::set_automatic(Settings::get(cx).updates.check_automatically)
        })
        .detach();
        return;
    }
    // Development builds don't phone home on their own.
    if cfg!(debug_assertions) {
        return;
    }
    window
        .spawn(cx, async move |cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            loop {
                let on = cx
                    .update(|_, cx| Settings::get(cx).updates.check_automatically)
                    .unwrap_or(false);
                if on && let Ok(Some(new)) = cx.background_spawn(async { newer_release() }).await {
                    cx.update(|window, cx| announce(&new, window, cx)).ok();
                }
                cx.background_executor().timer(INTERVAL).await;
            }
        })
        .detach();
}

/// "Check for Updates…": always answers, also when up to date or offline.
pub fn check_now(window: &mut Window, cx: &mut App) {
    #[cfg(target_os = "macos")]
    if sparkle::check() {
        return;
    }
    window.push_notification(
        Notification::info("Checking for updates…").id::<UpdateNote>(),
        cx,
    );
    window
        .spawn(cx, async move |cx| {
            let found = cx.background_spawn(async { newer_release() }).await;
            cx.update(|window, cx| {
                window.remove_notification::<UpdateNote>(cx);
                match found {
                    Ok(Some(new)) => announce(&new, window, cx),
                    Ok(None) => window.push_notification(
                        Notification::success(format!(
                            "Yardmaster {VERSION} is the latest version"
                        ))
                        .id::<UpdateNote>(),
                        cx,
                    ),
                    Err(e) => window.push_notification(
                        Notification::error(format!("Couldn't check for updates: {e}"))
                            .id::<UpdateNote>(),
                        cx,
                    ),
                }
            })
            .ok();
        })
        .detach();
}

/// Installed by Homebrew, which then also does the updating.
fn from_homebrew() -> bool {
    std::env::current_exe()
        .and_then(|p| p.canonicalize())
        .is_ok_and(|p| p.components().any(|c| c.as_os_str() == "Cellar"))
}

fn announce(version: &str, window: &mut Window, cx: &mut App) {
    let how = if from_homebrew() {
        format!("You have {VERSION}. Update with: brew upgrade yardmaster")
    } else {
        format!("You have {VERSION}.")
    };
    window.push_notification(
        Notification::info(how)
            .title(format!("Yardmaster {version} is available"))
            .id::<UpdateNote>()
            .action(|_, _, _| {
                Button::new("get-update")
                    .primary()
                    .label("See the release")
                    .on_click(|_, _, cx| cx.open_url(RELEASES))
            }),
        cx,
    );
}

/// The latest release's version if it is newer than this build. Uses the
/// system's `curl`, so proxies and certificates work as in the terminal.
fn newer_release() -> Result<Option<String>, String> {
    let mut cmd = std::process::Command::new("curl");
    cmd.args(["-sSL", "--max-time", "20", "-w", "\n%{http_code}"])
        .args(["-H", "Accept: application/vnd.github+json"])
        .args(["-A", "Yardmaster", LATEST])
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = cmd.output().map_err(|e| format!("curl: {e}"))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(err.lines().next().unwrap_or("no connection").to_string());
    }
    parse_latest(&String::from_utf8_lossy(&out.stdout), VERSION)
}

/// `body\nstatus` of the "latest release" request.
fn parse_latest(response: &str, current: &str) -> Result<Option<String>, String> {
    let (body, status) = response.rsplit_once('\n').unwrap_or((response, ""));
    match status.trim() {
        "200" => {}
        "404" => return Ok(None), // nothing released yet
        s => return Err(format!("GitHub answered {s}")),
    }
    let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
    let tag = v["tag_name"].as_str().unwrap_or_default();
    let tag = tag.strip_prefix('v').unwrap_or(tag);
    Ok(is_newer(tag, current).then(|| tag.to_string()))
}

/// Compare `major.minor.patch`; anything unparsable is never newer.
fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> Option<Vec<u64>> {
        let v: Option<Vec<u64>> = s.split('.').map(|p| p.parse().ok()).collect();
        v.filter(|v| v.len() == 3)
    };
    matches!((parse(candidate), parse(current)), (Some(a), Some(b)) if a > b)
}

#[cfg(target_os = "macos")]
mod sparkle {
    //! Sparkle is loaded at run time from the app bundle, so building from
    //! source needs neither the framework nor linker flags.

    use std::cell::Cell;
    use std::ffi::{CString, c_void};
    use std::os::unix::ffi::OsStrExt as _;
    use std::ptr::null_mut;

    use objc2::msg_send;
    use objc2::runtime::{AnyClass, AnyObject};

    thread_local! {
        /// `SPUStandardUpdaterController`, kept for the life of the app.
        /// Main thread only, as Sparkle requires.
        static CONTROLLER: Cell<*mut AnyObject> = const { Cell::new(null_mut()) };
    }

    /// Load and start Sparkle. False when this isn't a release bundle.
    pub fn start(automatic: bool) -> bool {
        let Some(lib) = std::env::current_exe()
            .ok()
            .and_then(|exe| {
                Some(
                    exe.parent()?
                        .parent()?
                        .join("Frameworks/Sparkle.framework/Sparkle"),
                )
            })
            .filter(|p| p.exists())
        else {
            return false;
        };
        let Ok(path) = CString::new(lib.as_os_str().as_bytes()) else {
            return false;
        };
        // SAFETY: a valid C string; the framework stays loaded.
        let handle: *mut c_void = unsafe { libc::dlopen(path.as_ptr(), libc::RTLD_NOW) };
        if handle.is_null() {
            log::error!("updates: could not load {}", lib.display());
            return false;
        }
        let Some(class) = AnyClass::get(c"SPUStandardUpdaterController") else {
            log::error!("updates: Sparkle has no SPUStandardUpdaterController");
            return false;
        };
        // SAFETY: called on the main thread after NSApplication started, with
        // the selectors and types of SPUStandardUpdaterController.h /
        // SPUUpdater.h. The controller is deliberately never released.
        unsafe {
            let obj: *mut AnyObject = msg_send![class, alloc];
            let obj: *mut AnyObject = msg_send![
                obj,
                initWithStartingUpdater: false,
                updaterDelegate: null_mut::<AnyObject>(),
                userDriverDelegate: null_mut::<AnyObject>()
            ];
            if obj.is_null() {
                return false;
            }
            CONTROLLER.set(obj);
            set_automatic(automatic);
            let _: () = msg_send![obj, startUpdater];
        }
        log::info!("updates: Sparkle started");
        true
    }

    pub fn set_automatic(on: bool) {
        let obj = CONTROLLER.get();
        if obj.is_null() {
            return;
        }
        // SAFETY: `obj` is the live controller; main thread.
        unsafe {
            let updater: *mut AnyObject = msg_send![obj, updater];
            let current: bool = msg_send![updater, automaticallyChecksForUpdates];
            if current != on {
                let _: () = msg_send![updater, setAutomaticallyChecksForUpdates: on];
            }
        }
    }

    /// Show Sparkle's own "checking…" window. False when not running.
    pub fn check() -> bool {
        let obj = CONTROLLER.get();
        if obj.is_null() {
            return false;
        }
        // SAFETY: `obj` is the live controller; main thread.
        let _: () = unsafe { msg_send![obj, checkForUpdates: null_mut::<AnyObject>()] };
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn versions() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("0.3.0-beta", "0.1.0"));
        assert!(!is_newer("", "0.1.0"));
    }

    #[::core::prelude::v1::test]
    fn latest_release_response() {
        let ok = |tag: &str| format!("{{\"tag_name\":\"{tag}\"}}\n200");
        assert_eq!(
            parse_latest(&ok("v0.2.0"), "0.1.0"),
            Ok(Some("0.2.0".into()))
        );
        assert_eq!(parse_latest(&ok("v0.1.0"), "0.1.0"), Ok(None));
        assert_eq!(
            parse_latest("{\"message\":\"Not Found\"}\n404", "0.1.0"),
            Ok(None)
        );
        assert!(parse_latest("rate limited\n403", "0.1.0").is_err());
    }
}
