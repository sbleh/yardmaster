//! `git fetch` with streamed progress.
//!
//! git writes progress to stderr (`\r`-separated updates) and, for
//! multi-remote fetches, "Fetching <remote>" to stdout. Both pipes are read on
//! helper threads and funnelled through a channel so `on_progress` runs on the
//! calling thread, in (approximately) the order git produced the output.

use crate::cmd::RawOutput;
use crate::parse::{ProgressLine, SegmentSplitter, parse_progress_line};
use crate::{Repo, Result};
use std::io::Read;
use std::sync::mpsc;
use ym_core::FetchProgress;

enum Msg {
    Segment(String),
    Done { stderr: bool, data: Vec<u8> },
}

fn pump<R: Read + Send + 'static>(mut r: R, stderr: bool, tx: mpsc::Sender<Msg>) {
    std::thread::spawn(move || {
        let mut all = Vec::new();
        let mut splitter = SegmentSplitter::default();
        let mut buf = [0u8; 8192];
        loop {
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    all.extend_from_slice(&buf[..n]);
                    splitter.push(&buf[..n], |seg| {
                        let _ = tx.send(Msg::Segment(seg.to_string()));
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        splitter.finish(|seg| {
            let _ = tx.send(Msg::Segment(seg.to_string()));
        });
        let _ = tx.send(Msg::Done { stderr, data: all });
    });
}

pub(crate) fn fetch(
    repo: &Repo,
    remote: Option<&str>,
    prune: bool,
    prune_tags: bool,
    on_progress: &mut dyn FnMut(FetchProgress),
) -> Result<()> {
    let mut cmd = repo.git_network().args(["fetch", "--progress"]);
    match remote {
        Some(r) => cmd = cmd.arg(r),
        None => cmd = cmd.arg("--all"),
    }
    if prune {
        cmd = cmd.arg("--prune");
    }
    if prune_tags {
        cmd = cmd.arg("--prune-tags");
    }
    let command = cmd.describe();
    let mut child = cmd.spawn()?;

    let (tx, rx) = mpsc::channel();
    let mut pending = 0;
    if let Some(out) = child.stdout.take() {
        pump(out, false, tx.clone());
        pending += 1;
    }
    if let Some(err) = child.stderr.take() {
        pump(err, true, tx.clone());
        pending += 1;
    }
    drop(tx);

    let mut current = remote.unwrap_or_default().to_string();
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    while pending > 0 {
        let Ok(msg) = rx.recv() else { break };
        match msg {
            Msg::Segment(seg) => match parse_progress_line(&seg) {
                Some(ProgressLine::Remote(r)) => {
                    current = r;
                    on_progress(FetchProgress {
                        remote: current.clone(),
                        phase: "Fetching".into(),
                        fraction: None,
                    });
                }
                Some(ProgressLine::Phase { phase, fraction }) => on_progress(FetchProgress {
                    remote: current.clone(),
                    phase,
                    fraction,
                }),
                None => {}
            },
            Msg::Done { stderr: true, data } => {
                stderr = data;
                pending -= 1;
            }
            Msg::Done {
                stderr: false,
                data,
            } => {
                stdout = data;
                pending -= 1;
            }
        }
    }
    let status = child.wait()?;
    RawOutput {
        command,
        stdout,
        stderr,
        code: status.code(),
        success: status.success(),
    }
    .into_result()
    .map(|_| ())
}
