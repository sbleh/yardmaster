//! Date and colour formatting helpers shared by the graph view and details panel.

use chrono::{Local, TimeZone};
use gpui_kit::{Hsla, Rgba};

use crate::settings::graph::DateFormat;

/// Short date for the Date column.
pub fn short_date(ts: i64, format: DateFormat, now: i64) -> String {
    let Some(dt) = Local.timestamp_opt(ts, 0).single() else {
        return String::new();
    };
    match format {
        DateFormat::DateTime => dt.format("%-d %b %Y %H:%M").to_string(),
        DateFormat::Date => dt.format("%-d %b %Y").to_string(),
        DateFormat::Iso => dt.format("%Y-%m-%d %H:%M").to_string(),
        DateFormat::Relative => relative(now - ts),
    }
}

/// Full date for tooltips and the details panel: `2026-12-03 14:05:09 +0100`.
pub fn long_date(ts: i64) -> String {
    Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|dt| dt.format("%a %-d %b %Y %H:%M:%S %z").to_string())
        .unwrap_or_default()
}

/// "5 minutes ago" style.
pub fn relative(secs: i64) -> String {
    let secs = secs.max(0);
    let (n, unit) = if secs < 60 {
        (secs, "second")
    } else if secs < 3600 {
        (secs / 60, "minute")
    } else if secs < 86_400 {
        (secs / 3600, "hour")
    } else if secs < 604_800 {
        (secs / 86_400, "day")
    } else if secs < 2_629_800 {
        (secs / 604_800, "week")
    } else if secs < 31_557_600 {
        (secs / 2_629_800, "month")
    } else {
        (secs / 31_557_600, "year")
    };
    if unit == "second" && n < 10 {
        return "just now".into();
    }
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// Parse `#rrggbb` / `#rrggbbaa`; falls back to grey.
pub fn parse_color(s: &str) -> Hsla {
    let hex = s.trim().trim_start_matches('#');
    let v = u32::from_str_radix(hex, 16).unwrap_or(0x808080);
    let rgba = match hex.len() {
        8 => Rgba {
            r: ((v >> 24) & 0xff) as f32 / 255.,
            g: ((v >> 16) & 0xff) as f32 / 255.,
            b: ((v >> 8) & 0xff) as f32 / 255.,
            a: (v & 0xff) as f32 / 255.,
        },
        _ => Rgba {
            r: ((v >> 16) & 0xff) as f32 / 255.,
            g: ((v >> 8) & 0xff) as f32 / 255.,
            b: (v & 0xff) as f32 / 255.,
            a: 1.,
        },
    };
    rgba.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_dates() {
        assert_eq!(relative(3), "just now");
        assert_eq!(relative(61), "1 minute ago");
        assert_eq!(relative(7200), "2 hours ago");
        assert_eq!(relative(86_400 * 3), "3 days ago");
    }

    #[test]
    fn colors() {
        let c = parse_color("#ff0000");
        assert!((c.s - 1.0).abs() < 0.01);
    }
}
