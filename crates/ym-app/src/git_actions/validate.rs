//! Branch / tag name validation, following the rules of
//! `git check-ref-format` (our own implementation).

/// `Err(message)` when `name` cannot be used as a branch or tag name.
pub fn ref_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("Enter a name".into());
    }
    if name == "@" {
        return Err("“@” is not a valid name".into());
    }
    if let Some(c) = name
        .chars()
        .find(|c| c.is_control() || c.is_whitespace() || "~^:?*[\\".contains(*c))
    {
        let what = if c.is_whitespace() {
            "spaces".to_string()
        } else if c.is_control() {
            "control characters".to_string()
        } else {
            format!("“{c}”")
        };
        return Err(format!("Names can't contain {what}"));
    }
    if name.starts_with('-') {
        return Err("Names can't start with “-”".into());
    }
    if name.starts_with('/') || name.ends_with('/') || name.contains("//") {
        return Err("Slashes must separate non-empty parts".into());
    }
    if name.contains("..") {
        return Err("Names can't contain “..”".into());
    }
    if name.contains("@{") {
        return Err("Names can't contain “@{”".into());
    }
    if name.ends_with('.') {
        return Err("Names can't end with “.”".into());
    }
    for part in name.split('/') {
        if part.starts_with('.') {
            return Err("Name parts can't start with “.”".into());
        }
        if part.ends_with(".lock") {
            return Err("Name parts can't end with “.lock”".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::ref_name;

    #[::core::prelude::v1::test]
    fn valid_names() {
        for n in [
            "main",
            "feature/login",
            "v1.2.3",
            "fix-1_2",
            "a/b/c",
            "ünïcode",
            "x@y",
        ] {
            assert!(ref_name(n).is_ok(), "{n}");
        }
    }

    #[::core::prelude::v1::test]
    fn invalid_names() {
        for n in [
            "",
            "@",
            "has space",
            "tab\tx",
            "a~b",
            "a^b",
            "a:b",
            "a?b",
            "a*b",
            "a[b",
            "a\\b",
            "-x",
            "/x",
            "x/",
            "a//b",
            "a..b",
            "a@{b",
            "x.",
            ".x",
            "a/.b",
            "x.lock",
            "a/b.lock/c",
        ] {
            assert!(ref_name(n).is_err(), "{n:?}");
        }
    }
}
