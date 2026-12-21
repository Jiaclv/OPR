//! Port of `odoo/tools/parse_version.py`.
//!
//! It lives in the base crate because the server core uses it before any tools
//! crate is available; `odoo_tools::parse_version` re-exports it.

/// Convert a version string to a chronologically-sortable key.
///
/// Numeric portions are padded to 8 digits so they compare numerically; dots are
/// dropped but dashes retained; "pre", "preview" and "rc" sort as release
/// candidates, "dev" before everything. This mirrors `parse_version` from the
/// setuptools project, which Odoo vendored: `("0", "4.2", "4.2.3.4",
/// "5.0.0-alpha", "5.0.0-rc1", "5.0.0-rc1.1", "5.0.0_rc2", "5.0.0_rc3",
/// "5.0.0")` and `("5.0.0-0_rc3", "5.0.0-1dev", "5.0.0-1")` are increasing.
pub fn parse_version(s: &str) -> Vec<String> {
    let s = if s.is_empty() { "0.1" } else { s }.to_lowercase();
    let bytes = s.as_bytes();
    let mut parts: Vec<String> = Vec::new();
    let mut i = 0;
    // How parse_version treats one part yielded by _parse_version_parts().
    macro_rules! keep {
        ($part:expr) => {{
            let part: String = $part;
            if part.starts_with('*') {
                if part.as_str() < "*final" {
                    // remove '-' before a prerelease tag
                    while parts.last().map(|p| p.as_str()) == Some("*final-") {
                        parts.pop();
                    }
                }
                // remove trailing zeros from each series of numeric parts
                while parts.last().map(|p| p.as_str()) == Some("00000000") {
                    parts.pop();
                }
            }
            parts.push(part);
        }};
    }
    while i < bytes.len() {
        let c = bytes[i];
        let start = i;
        if c.is_ascii_digit() {
            while i < bytes.len() && bytes[i].is_ascii_digit() {
                i += 1;
            }
        } else if c.is_ascii_lowercase() {
            while i < bytes.len() && bytes[i].is_ascii_lowercase() {
                i += 1;
            }
        } else if c == b'.' || c == b'-' {
            i += 1;
        } else {
            // Not matched by component_re: dropped, like re.split() does.
            i += 1;
            continue;
        }
        let part = replace(&s[start..i]);
        if part.is_empty() || part == "." {
            continue;
        }
        if part.as_bytes()[0].is_ascii_digit() {
            // pad for numeric comparison
            keep!(format!("{part:0>8}"));
        } else {
            keep!(format!("*{part}"));
        }
    }
    // ensure that alpha/beta/candidate are before final
    keep!("*final".to_string());
    parts
}

fn replace(part: &str) -> String {
    match part {
        "pre" | "preview" => "c",
        "-" => "final-",
        "_" => "final-",
        "rc" => "c",
        "dev" => "@",
        "saas" | "~" => "",
        other => other,
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_increasing(versions: &[&str]) -> bool {
        let parsed: Vec<Vec<String>> = versions.iter().map(|v| parse_version(v)).collect();
        parsed.windows(2).all(|w| w[0] < w[1])
    }

    #[test]
    fn setuptools_examples() {
        assert!(is_increasing(&[
            "0", "4.2", "4.2.3.4", "5.0.0-alpha", "5.0.0-rc1", "5.0.0-rc1.1", "5.0.0_rc2", "5.0.0_rc3", "5.0.0"
        ]));
        assert!(is_increasing(&["5.0.0-0_rc3", "5.0.0-1dev", "5.0.0-1"]));
        assert!(is_increasing(&["17.0.1.1", "saas~17.1.1", "18.0.1.0"]));
    }

    #[test]
    fn equal_versions() {
        assert_eq!(parse_version("2.4"), parse_version("2.4.0"));
        assert_eq!(parse_version(""), parse_version("0.1"));
        assert!(parse_version("1.2.3.4") > parse_version("1.2.3"));
    }
}
