//! Commit details panel + diff viewer (owned by the graph view work stream).
//!
//! * [`panel`] — the docked panel: summary, file list/tree, diff area.
//! * [`files`] — file tree/list model and rows.
//! * [`diff`]  — `FileDiff` → patch conversion and the diff viewer.

pub mod diff;
pub mod files;
pub mod panel;

pub use panel::{DetailsEvent, DetailsPanel, DetailsRequest};
