//! Port of `odoo/release.py`: version information about this server.

pub const ALPHA: &str = "alpha";
pub const BETA: &str = "beta";
pub const RELEASE_CANDIDATE: &str = "candidate";
pub const FINAL: &str = "final";

pub const RELEASE_LEVELS: [&str; 4] = [ALPHA, BETA, RELEASE_CANDIDATE, FINAL];

fn release_level_display(level: &str) -> &'static str {
    match level {
        ALPHA => "a",
        BETA => "b",
        RELEASE_CANDIDATE => "rc",
        _ => "",
    }
}

/// `version_info`: `(MAJOR, MINOR, MICRO, RELEASE_LEVEL, SERIAL)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct VersionInfo {
    pub major: i32,
    pub minor: i32,
    pub micro: i32,
    pub release_level: i32,
    pub serial: i32,
}

pub const VERSION_MAJOR: i32 = 20;
pub const VERSION_MINOR: i32 = 0;
pub const VERSION_MICRO: i32 = 0;
pub const RELEASE_LEVEL: &str = FINAL;
pub const RELEASE_SERIAL: i32 = 0;

/// The version of the Python source tree this Rust port was made from.
pub const VERSION: &str = "20.0+e-20261219";

pub const SERIES: &str = "20.0";

pub const PRODUCT_NAME: &str = "Odoo";
pub const DESCRIPTION: &str = "Odoo Server";
pub const LONG_DESC: &str = "Odoo is a complete ERP and CRM. The main features are accounting (analytic
and financial), stock management, sales and purchases management, tasks
automation, marketing campaigns, help desk, POS, etc. Technical features include
a distributed server, an object database, a dynamic GUI,
customizable reports, and XML-RPC interfaces.
";
pub const URL: &str = "https://www.odoo.com";
pub const AUTHOR: &str = "OpenERP S.A.";
pub const AUTHOR_EMAIL: &str = "info@odoo.com";
pub const LICENSE: &str = "LGPL-3";

pub const NT_SERVICE_NAME: &str = "odoo-server-20.0";

pub const MIN_PG_VERSION: i32 = 16;

/// `version_info` as a comparable tuple: `(20, 0, 0, FINAL, 0)` where `FINAL`
/// sorts after alpha, beta and candidate.
pub fn version_info() -> VersionInfo {
    let level = RELEASE_LEVELS.iter().position(|&l| l == RELEASE_LEVEL).unwrap_or(3) as i32;
    VersionInfo { major: VERSION_MAJOR, minor: VERSION_MINOR, micro: VERSION_MICRO, release_level: level, serial: RELEASE_SERIAL }
}

/// `major_version` / `series`: `"20.0"`.
pub fn major_version() -> &'static str {
    SERIES
}

/// Whether `series` (a module version's first two components) is the current one.
pub fn version_info_string() -> String {
    format!(
        "{}.{}.{}{}{}",
        VERSION_MAJOR,
        VERSION_MINOR,
        VERSION_MICRO,
        release_level_display(RELEASE_LEVEL),
        if RELEASE_SERIAL == 0 { String::new() } else { RELEASE_SERIAL.to_string() }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version() {
        assert_eq!(version_info_string(), "20.0.0");
        assert_eq!(major_version(), "20.0");
        assert_eq!(release_level_display(RELEASE_LEVEL), "");
    }
}
