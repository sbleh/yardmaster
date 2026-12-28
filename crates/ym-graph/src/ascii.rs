//! Compact text rendering of a layout, for tests and debugging.
//!
//! Each table row becomes one line: lanes are two characters apart, the node
//! is drawn as `*` (normal), `o` (current), `U` (uncommitted), `S` (stash) or
//! `M` (merge), any other line passing through the row as `|`. The row label
//! and colour index follow. Between two rows a connector line shows the
//! segments: `|` straight (`:` for uncommitted lines), `\` moving right, `/`
//! moving left (`-` fills multi-lane jumps). A final `~` line marks edges that
//! run off the bottom.

use crate::{GraphLayout, NodeStyle, Segment};

fn put(line: &mut Vec<u8>, col: usize, ch: u8) {
    if line.len() <= col {
        line.resize(col + 1, b' ');
    }
    // Lines never overwrite nodes / verticals already drawn in a connector.
    if line[col] == b' ' || line[col] == b'-' {
        line[col] = ch;
    }
}

fn connector(segs: &[&Segment]) -> String {
    let mut line = Vec::new();
    for s in segs {
        let (a, b) = (s.from.lane as usize, s.to.lane as usize);
        if a == b {
            put(&mut line, 2 * a, if s.uncommitted { b':' } else { b'|' });
        } else if b > a {
            put(&mut line, 2 * a + 1, b'\\');
            for c in 2 * a + 2..2 * b {
                put(&mut line, c, b'-');
            }
        } else {
            put(&mut line, 2 * a - 1, b'/');
            for c in 2 * b + 1..2 * a - 1 {
                put(&mut line, c, b'-');
            }
        }
    }
    String::from_utf8(line)
        .expect("ascii")
        .trim_end()
        .to_string()
}

/// Render `layout`; `labels[r]` is printed after row `r` (missing labels are blank).
pub fn render(layout: &GraphLayout, labels: &[&str]) -> String {
    let n = layout.rows.len() as u32;
    let mut out = String::new();
    for r in 0..n {
        let row = &layout.rows[r as usize];
        let mut line = Vec::new();
        let mut from_here: Vec<&Segment> = Vec::new();
        for (_, s) in layout.segments_in(r..r + 1) {
            if s.to.row == r {
                put(&mut line, 2 * s.to.lane as usize, b'|');
            }
            if s.from.row == r {
                put(&mut line, 2 * s.from.lane as usize, b'|');
                from_here.push(s);
            }
        }
        let node = match row.node {
            NodeStyle::Normal => b'*',
            NodeStyle::Current => b'o',
            NodeStyle::Uncommitted => b'U',
            NodeStyle::Stash => b'S',
            NodeStyle::Merge => b'M',
        };
        let col = 2 * row.lane as usize;
        if line.len() <= col {
            line.resize(col + 1, b' ');
        }
        line[col] = node;
        let width_cols = (2 * row.width as usize).saturating_sub(1).max(line.len());
        line.resize(width_cols, b' ');
        let label = labels.get(r as usize).copied().unwrap_or("");
        let text = format!(
            "{}  {} c{}",
            String::from_utf8(line).expect("ascii"),
            label,
            row.color
        );
        out.push_str(text.trim_end());
        out.push('\n');
        // Sort for deterministic output.
        from_here.sort_by_key(|s| (s.from.lane, s.to.lane));
        let c = connector(&from_here);
        if !c.is_empty() {
            out.push_str(&c);
            out.push('\n');
            if r + 1 == n {
                out.push_str("~\n");
            }
        }
    }
    out
}
