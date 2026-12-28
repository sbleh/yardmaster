//! Small helpers shared by the shell's views.

use std::time::Instant;

use gpui_kit::component::{Icon, Sizable, spinner::Spinner};
use gpui_kit::*;

pub use gpui_kit::assets::IconName as Lucide;

/// "just now", "3m ago", "2h ago", "4d ago".
pub fn time_ago(at: Instant) -> String {
    let secs = at.elapsed().as_secs();
    match secs {
        0..=44 => "just now".into(),
        45..=3599 => format!("{}m ago", (secs / 60).max(1)),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        _ => format!("{}d ago", secs / 86_400),
    }
}

/// Subsequence fuzzy match. Higher is better; `None` = no match.
/// Rewards consecutive runs, word starts and early matches.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    let query: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if query.is_empty() {
        return Some(0);
    }
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let mut score = 0i32;
    let mut qi = 0;
    let mut prev_match: Option<usize> = None;
    for (i, c) in lower.iter().enumerate() {
        if qi < query.len() && *c == query[qi] {
            let word_start = i == 0
                || !chars[i - 1].is_alphanumeric()
                || (chars[i].is_uppercase() && chars[i - 1].is_lowercase());
            score += 1;
            if word_start {
                score += 8;
            }
            if prev_match == Some(i.wrapping_sub(1)) {
                score += 5;
            }
            if i < 4 {
                score += 2;
            }
            prev_match = Some(i);
            qi += 1;
        }
    }
    if qi < query.len() {
        return None;
    }
    // Prefer shorter texts slightly.
    Some(score * 4 - chars.len() as i32 / 4)
}

pub fn icon(name: Lucide) -> Icon {
    Icon::new(name)
}

/// A small inline spinner.
pub fn spinner() -> Spinner {
    Spinner::new().xsmall()
}

/// Coloured status dot.
pub fn dot(color: Hsla) -> Div {
    div().size(px(7.)).rounded_full().bg(color).flex_shrink_0()
}

#[cfg(test)]
mod tests {
    use super::fuzzy_score;

    #[::core::prelude::v1::test]
    fn fuzzy() {
        assert!(fuzzy_score("ftch", "Fetch").is_some());
        assert!(fuzzy_score("xyz", "Fetch").is_none());
        assert!(
            fuzzy_score("fa", "Fetch All").unwrap()
                > fuzzy_score("fa", "Refresh All").unwrap_or(-100)
        );
        assert_eq!(fuzzy_score("", "x"), Some(0));
    }
}
