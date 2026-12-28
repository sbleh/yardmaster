//! Running the `git` executable.
//!
//! Every git invocation of the crate goes through [`GitCommand`]: no shell is
//! involved, the environment is normalised for machine-readable output
//! (`LC_ALL=C`, no pager, no colours) and git is never allowed to block on a
//! terminal prompt.

use crate::{Error, Result};
use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::Path;
use std::process::{Child, Command, Stdio};

/// Name of the git executable (resolved through `PATH`).
const GIT: &str = "git";

/// Builder for one git invocation.
pub(crate) struct GitCommand {
    cmd: Command,
    /// Arguments (for error messages).
    args: Vec<OsString>,
    stdin: Option<Vec<u8>>,
}

impl GitCommand {
    /// `git <args>` run in `dir`.
    pub(crate) fn new(dir: &Path) -> GitCommand {
        let mut cmd = Command::new(GIT);
        cmd.current_dir(dir)
            // Parsed output must not be translated.
            .env("LC_ALL", "C")
            .env("LANGUAGE", "C")
            // Never wait for a username/password on a terminal we do not have.
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_PAGER", "cat")
            .env("PAGER", "cat")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .args([
                "--no-pager",
                "-c",
                "color.ui=false",
                "-c",
                "core.quotepath=false",
                "-c",
                "log.showSignature=false",
            ]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        GitCommand {
            cmd,
            args: Vec::new(),
            stdin: None,
        }
    }

    /// For read-only commands: do not take optional locks (e.g. the index
    /// refresh of `git status`), so we never fight with the user's own git
    /// processes and do not trigger our own file watcher.
    pub(crate) fn read_only(mut self) -> Self {
        self.cmd.env("GIT_OPTIONAL_LOCKS", "0");
        // Paths we pass are file names, never pathspec patterns.
        self.cmd.env("GIT_LITERAL_PATHSPECS", "1");
        self
    }

    /// For commands that talk to remotes: never prompt for SSH passwords or
    /// host keys on a terminal. Respects a user-provided SSH command.
    pub(crate) fn network(mut self, has_configured_ssh_command: bool) -> Self {
        if !has_configured_ssh_command
            && std::env::var_os("GIT_SSH_COMMAND").is_none()
            && std::env::var_os("GIT_SSH").is_none()
        {
            self.cmd.env("GIT_SSH_COMMAND", "ssh -o BatchMode=yes");
        }
        self
    }

    pub(crate) fn arg(mut self, arg: impl AsRef<OsStr>) -> Self {
        self.args.push(arg.as_ref().to_owned());
        self.cmd.arg(arg);
        self
    }

    pub(crate) fn args<I, S>(mut self, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        for a in args {
            self = self.arg(a);
        }
        self
    }

    /// Bytes written to the command's stdin.
    pub(crate) fn stdin(mut self, data: Vec<u8>) -> Self {
        self.stdin = Some(data);
        self.cmd.stdin(Stdio::piped());
        self
    }

    /// Short description for errors: the git sub-command and its arguments.
    pub(crate) fn describe(&self) -> String {
        self.args
            .iter()
            .map(|a| a.to_string_lossy())
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub(crate) fn spawn(&mut self) -> Result<Child> {
        self.cmd.spawn().map_err(spawn_error)
    }

    /// Run to completion and return raw output, regardless of the exit code.
    pub(crate) fn output_raw(mut self) -> Result<RawOutput> {
        let mut child = self.spawn()?;
        let writer = match (self.stdin.take(), child.stdin.take()) {
            (Some(data), Some(mut pipe)) => Some(std::thread::spawn(move || {
                // A closed pipe (git exited early) is not an error worth reporting.
                let _ = pipe.write_all(&data);
            })),
            _ => None,
        };
        let out = child.wait_with_output()?;
        if let Some(w) = writer {
            let _ = w.join();
        }
        Ok(RawOutput {
            command: self.describe(),
            stdout: out.stdout,
            stderr: out.stderr,
            code: out.status.code(),
            success: out.status.success(),
        })
    }

    /// Run and return stdout; a non-zero exit code is an [`Error::Command`].
    pub(crate) fn output(self) -> Result<Vec<u8>> {
        self.output_raw()?.into_result()
    }

    /// Like [`GitCommand::output`] but lossily decoded as UTF-8.
    pub(crate) fn output_string(self) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.output()?).into_owned())
    }
}

/// Output of a finished git process.
pub(crate) struct RawOutput {
    pub command: String,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub code: Option<i32>,
    pub success: bool,
}

impl RawOutput {
    pub(crate) fn into_error(self) -> Error {
        Error::Command {
            command: self.command,
            stdout: String::from_utf8_lossy(&self.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&self.stderr).into_owned(),
            code: self.code,
        }
    }

    pub(crate) fn into_result(self) -> Result<Vec<u8>> {
        if self.success {
            Ok(self.stdout)
        } else {
            Err(self.into_error())
        }
    }
}

pub(crate) fn spawn_error(e: std::io::Error) -> Error {
    if e.kind() == std::io::ErrorKind::NotFound {
        Error::GitNotFound
    } else {
        Error::Io(e)
    }
}

/// Split NUL-separated output into tokens (a trailing NUL does not produce an
/// empty last token).
pub(crate) fn split_nul(data: &[u8]) -> impl Iterator<Item = &[u8]> {
    let data = data.strip_suffix(b"\0").unwrap_or(data);
    let empty = data.is_empty();
    data.split(|b| *b == 0).filter(move |_| !empty)
}

/// Lossy UTF-8 conversion of one token.
pub(crate) fn s(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Lines of text output, CRLF-safe, without empty trailing line.
pub(crate) fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(|l| l.strip_suffix('\r').unwrap_or(l))
}
