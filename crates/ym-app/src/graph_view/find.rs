//! Find: matching rows against a query (subject, hash prefix, author, ref
//! names), case-insensitive by default with an optional regex mode.

use std::ops::Range;

use regex::{Regex, RegexBuilder};

use super::rows::{DisplayRow, GraphModel, RefBadge, RowKind};

#[derive(Clone, Debug)]
pub struct Matcher {
    re: Regex,
    /// Lower-case hex query, also matched as a hash prefix.
    hash_prefix: Option<String>,
}

impl Matcher {
    pub fn new(query: &str, case_sensitive: bool, regex: bool) -> Result<Option<Matcher>, String> {
        if query.is_empty() {
            return Ok(None);
        }
        let pattern = if regex {
            query.to_string()
        } else {
            regex::escape(query)
        };
        let re = RegexBuilder::new(&pattern)
            .case_insensitive(!case_sensitive)
            .size_limit(1 << 20)
            .build()
            .map_err(|e| {
                e.to_string()
                    .lines()
                    .last()
                    .unwrap_or("invalid regex")
                    .trim()
                    .to_string()
            })?;
        let q = query.trim().to_ascii_lowercase();
        let hash_prefix = (q.len() >= 3 && q.chars().all(|c| c.is_ascii_hexdigit())).then_some(q);
        Ok(Some(Matcher { re, hash_prefix }))
    }

    pub fn is_match(&self, row: &DisplayRow) -> bool {
        if row.kind == RowKind::Uncommitted {
            return false;
        }
        if let Some(h) = &self.hash_prefix
            && row.id.starts_with(h.as_str())
        {
            return true;
        }
        if self.re.is_match(&row.subject) || self.re.is_match(&row.author) {
            return true;
        }
        row.refs.iter().any(|b| match b {
            RefBadge::Local { name, remotes, .. } => {
                self.re.is_match(name)
                    || remotes
                        .iter()
                        .any(|r| self.re.is_match(&format!("{r}/{name}")))
            }
            other => self.re.is_match(&other.label()),
        })
    }

    /// Byte ranges to highlight in `text`.
    pub fn ranges(&self, text: &str) -> Vec<Range<usize>> {
        self.re
            .find_iter(text)
            .filter(|m| !m.as_str().is_empty())
            .map(|m| m.range())
            .take(32)
            .collect()
    }

    pub fn hash_matches(&self, id: &str) -> bool {
        self.hash_prefix
            .as_deref()
            .is_some_and(|h| id.starts_with(h))
    }
}

/// Rows matching `matcher`, ascending.
pub fn find_rows(model: &GraphModel, matcher: &Matcher) -> Vec<usize> {
    model
        .rows
        .iter()
        .enumerate()
        .filter(|(_, r)| matcher.is_match(r))
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(subject: &str, id: &str) -> DisplayRow {
        DisplayRow {
            kind: RowKind::Commit,
            id: id.into(),
            short_id: id.into(),
            parents: vec![],
            subject: subject.to_string().into(),
            author: "Grace Hopper".into(),
            author_email: "".into(),
            time: 0,
            refs: vec![RefBadge::Local {
                name: "dev".into(),
                is_head: false,
                remotes: vec!["origin".into()],
            }],
            is_merge: false,
            submodules: vec![],
            stash: None,
            changed_paths: 0,
        }
    }

    #[test]
    fn matching() {
        let m = Matcher::new("LOGIN", false, false).unwrap().unwrap();
        assert!(m.is_match(&row("feat(login): form", "abc")));
        assert!(!m.is_match(&row("other", "abc")));
        let m = Matcher::new("abc12", false, false).unwrap().unwrap();
        assert!(m.is_match(&row("x", "abc1234")));
        let m = Matcher::new("origin/dev", false, false).unwrap().unwrap();
        assert!(m.is_match(&row("x", "1")));
        let m = Matcher::new("^feat\\(", false, true).unwrap().unwrap();
        assert!(m.is_match(&row("feat(x)", "1")));
        assert!(Matcher::new("(", false, true).is_err());
        assert_eq!(m.ranges("feat(x)"), vec![0..5]);
    }
}
