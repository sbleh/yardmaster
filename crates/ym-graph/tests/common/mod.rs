#![allow(dead_code)]

use ym_graph::{GraphLayout, GraphRow, LayoutOptions, RowKind, ascii, layout};

/// Build rows from `"id: parent parent"` specs. A `U ` prefix marks the
/// uncommitted row, `S ` a stash row.
pub fn rows(spec: &[&str]) -> Vec<GraphRow> {
    spec.iter()
        .map(|line| {
            let (kind, line) = if let Some(rest) = line.strip_prefix("U ") {
                (RowKind::Uncommitted, rest)
            } else if let Some(rest) = line.strip_prefix("S ") {
                (RowKind::Stash, rest)
            } else {
                (RowKind::Commit, *line)
            };
            let (id, parents) = line.split_once(':').unwrap_or((line, ""));
            GraphRow {
                id: id.trim().to_string(),
                parents: parents.split_whitespace().map(str::to_string).collect(),
                kind,
            }
        })
        .collect()
}

pub fn render_with(spec: &[&str], options: &LayoutOptions) -> (GraphLayout, String) {
    let rows = rows(spec);
    let l = layout(&rows, options);
    let labels: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let s = ascii::render(&l, &labels);
    (l, s)
}

pub fn render(spec: &[&str]) -> String {
    render_with(spec, &LayoutOptions::default()).1
}

/// Tiny deterministic PRNG (xorshift64*).
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    pub fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
}
