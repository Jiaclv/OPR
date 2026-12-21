//! Port of `odoo/tools/_vendor/useragents.py` (unit: tools-g).
//!
//! Vendored copy of `werkzeug.useragents` (BSD-3-Clause, copyright 2007
//! Pallets), kept in Odoo to prevent errors with werkzeug 2.1. This module
//! provides a helper to inspect user agent strings: it is far from complete
//! but should work for most of the currently available browsers.

use std::fmt;

use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

/// The `platforms` table: (regex, name) as written in the Python source.
const PLATFORMS: &[(&str, &str)] = &[
    ("cros", "chromeos"),
    ("iphone|ios", "iphone"),
    ("ipad", "ipad"),
    (r"darwin|mac|os\s*x", "macos"),
    ("win", "windows"),
    (r"android", "android"),
    ("netbsd", "netbsd"),
    ("openbsd", "openbsd"),
    ("freebsd", "freebsd"),
    ("dragonfly", "dragonflybsd"),
    ("(sun|i86)os", "solaris"),
    (r"x11|lin(\b|ux)?", "linux"),
    (r"nintendo\s+wii", "wii"),
    ("irix", "irix"),
    ("hp-?ux", "hpux"),
    ("aix", "aix"),
    ("sco|unix_sv", "sco"),
    ("bsd", "bsd"),
    ("amiga", "amiga"),
    ("blackberry|playbook", "blackberry"),
    ("symbian", "symbian"),
];

/// The `browsers` table: (regex, name).
const BROWSERS: &[(&str, &str)] = &[
    ("googlebot", "google"),
    ("msnbot", "msn"),
    ("yahoo", "yahoo"),
    ("ask jeeves", "ask"),
    (r"aol|america\s+online\s+browser", "aol"),
    ("opera", "opera"),
    ("edge|edg", "edge"),
    ("chrome|crios", "chrome"),
    ("seamonkey", "seamonkey"),
    ("firefox|firebird|phoenix|iceweasel", "firefox"),
    ("galeon", "galeon"),
    ("safari|version", "safari"),
    ("webkit", "webkit"),
    ("camino", "camino"),
    ("konqueror", "konqueror"),
    ("k-meleon", "kmeleon"),
    ("netscape", "netscape"),
    (r"msie|microsoft\s+internet\s+explorer|trident/.+? rv:", "msie"),
    ("lynx", "lynx"),
    ("links", "links"),
    ("Baiduspider", "baidu"),
    ("bingbot", "bing"),
    ("mozilla", "mozilla"),
];

/// `_browser_version_re`: the version is captured right after the browser name.
const BROWSER_VERSION_RE: &str = r"(?:{})[/\sa-z(]*(\d+[.\da-z]+)?";

/// `_language_re`.
static LANGUAGE_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?:;\s*|\s+)(\b\w{2}\b(?:-\b\w{2}\b)?)\s*;|(?:\(|\[|;)\s*(\b\w{2}\b(?:-\b\w{2}\b)?)\s*(?:\]|\)|;)")
        .unwrap()
});

/// The platform, browser, version and language found in a user agent string
/// (the 4-tuple returned by `UserAgentParser.__call__`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedUserAgent {
    pub platform: Option<&'static str>,
    pub browser: Option<&'static str>,
    pub version: Option<String>,
    pub language: Option<String>,
}

/// A simple user agent parser. Used by the `UserAgent`.
#[derive(Debug)]
pub struct UserAgentParser {
    platforms: Vec<(&'static str, Regex)>,
    browsers: Vec<(&'static str, Regex)>,
}

impl Default for UserAgentParser {
    fn default() -> Self {
        Self::new()
    }
}

impl UserAgentParser {
    /// `__init__`: compile the platform and browser tables (case-insensitive,
    /// like `re.I`).
    pub fn new() -> Self {
        let platforms = PLATFORMS
            .iter()
            .map(|&(pattern, name)| (name, Regex::new(&format!("(?i)(?:{pattern})")).unwrap()))
            .collect();
        let browsers = BROWSERS
            .iter()
            .map(|&(pattern, name)| (name, Regex::new(&format!("(?i){}", BROWSER_VERSION_RE.replace("{}", pattern))).unwrap()))
            .collect();
        UserAgentParser { platforms, browsers }
    }

    /// `__call__(user_agent)`: search the user agent string for the first
    /// matching platform, browser (with its version) and language.
    pub fn parse(&self, user_agent: &str) -> ParsedUserAgent {
        let mut platform = None;
        for &(name, ref regex) in &self.platforms {
            if regex.is_match(user_agent) {
                platform = Some(name);
                break;
            }
        }
        let mut browser = None;
        let mut version = None;
        for &(name, ref regex) in &self.browsers {
            if let Some(captures) = regex.captures(user_agent) {
                browser = Some(name);
                version = captures.get(1).map(|v| v.as_str().to_string());
                break;
            }
        }
        let language = LANGUAGE_RE
            .captures(user_agent)
            .and_then(|c| c.get(1).or_else(|| c.get(2)).map(|g| g.as_str().to_string()));
        ParsedUserAgent { platform, browser, version, language }
    }
}

/// The parser shared by every `UserAgent` (`_parser` class attribute).
static PARSER: Lazy<UserAgentParser> = Lazy::new(UserAgentParser::new);

/// Represents a user agent. Pass it a user agent string (or a WSGI environ,
/// see [`UserAgent::from_environ`]) and inspect some of its details through
/// the attributes.
#[derive(Clone)]
pub struct UserAgent {
    /// `string`: the raw user agent string.
    pub string: String,
    /// `platform`: the browser platform (`windows`, `macos`, `linux`,
    /// `android`, ...).
    pub platform: Option<&'static str>,
    /// `browser`: the browser name (`chrome`, `firefox`, `safari`, `msie`,
    /// `google` (crawler), ...).
    pub browser: Option<&'static str>,
    /// `version`: the version of the browser.
    pub version: Option<String>,
    /// `language`: the language of the browser.
    pub language: Option<String>,
}

impl UserAgent {
    /// `UserAgent(user_agent_string)`.
    pub fn new(environ_or_string: &str) -> Self {
        let parsed = PARSER.parse(environ_or_string);
        UserAgent {
            string: environ_or_string.to_string(),
            platform: parsed.platform,
            browser: parsed.browser,
            version: parsed.version,
            language: parsed.language,
        }
    }

    /// `UserAgent(environ)`: take the user agent from the WSGI environ key
    /// `HTTP_USER_AGENT` (an empty string when missing).
    pub fn from_environ(environ: &Object) -> Self {
        let user_agent = environ
            .get("HTTP_USER_AGENT")
            .and_then(Value::as_str)
            .unwrap_or("");
        Self::new(user_agent)
    }

    /// `to_header()`: the raw user agent string (a WSGI header value).
    pub fn to_header(&self) -> &str {
        &self.string
    }

    /// `__bool__`: the user agent is truthy when a browser was recognized.
    pub fn is_truthy(&self) -> bool {
        self.browser.is_some()
    }
}

impl fmt::Display for UserAgent {
    /// `__str__`: the raw user agent string.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.string)
    }
}

impl fmt::Debug for UserAgent {
    /// `__repr__`: `<UserAgent 'chrome'/120.0.0.0>` (Python `repr` shapes).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let browser = match self.browser {
            Some(name) => Value::from(name).py_repr(),
            None => "None".to_string(),
        };
        let version = self.version.as_deref().unwrap_or("None");
        write!(f, "<UserAgent {browser}/{version}>")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Expectations generated with the Python implementation.
    #[test]
    fn parser_matches_python() {
        for (ua, (platform, browser, version, language)) in [
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                (Some("windows"), Some("chrome"), Some("120.0.0.0"), None),
            ),
            (
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
                (Some("linux"), Some("chrome"), Some("120.0.0.0"), None),
            ),
            (
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1 Safari/605.1.15",
                (Some("macos"), Some("safari"), Some("17.1"), None),
            ),
            (
                "Mozilla/5.0 (iPhone; CPU iPhone OS 17_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1 Mobile/15E148 Safari/604.1",
                (Some("iphone"), Some("safari"), Some("17.1"), None),
            ),
            (
                "Mozilla/5.0 (iPad; CPU OS 17_1 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.1 Mobile/15E148 Safari/604.1",
                (Some("ipad"), Some("safari"), Some("17.1"), None),
            ),
            (
                "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Mobile Safari/537.36",
                (Some("android"), Some("chrome"), Some("120.0.0.0"), Some("13")),
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36 Edg/120.0.0.0",
                (Some("windows"), Some("edge"), Some("120.0.0.0"), None),
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:121.0) Gecko/20100101 Firefox/121.0",
                (Some("windows"), Some("firefox"), Some("121.0"), None),
            ),
            (
                "Mozilla/5.0 (compatible; Googlebot/2.1; +http://www.google.com/bot.html)",
                (None, Some("google"), Some("2.1"), None),
            ),
            (
                "Mozilla/5.0 (compatible; bingbot/2.0; +http://www.bing.com/bingbot.htm)",
                (None, Some("bing"), Some("2.0"), None),
            ),
            (
                "Mozilla/4.0 (compatible; MSIE 6.0; Windows NT 5.1)",
                (Some("windows"), Some("msie"), Some("6.0"), None),
            ),
            (
                "Mozilla/5.0 (X11; CrOS x86_64 15437.14.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/118.0.0.0 Safari/537.36",
                (Some("chromeos"), Some("chrome"), Some("118.0.0.0"), None),
            ),
            (
                "Opera/9.80 (Windows NT 6.1) Presto/2.12.388 Version/12.18",
                (Some("windows"), Some("opera"), Some("9.80"), None),
            ),
            (
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36 ; fr-FR",
                (Some("windows"), Some("chrome"), Some("120.0.0.0"), None),
            ),
            ("curl/8.0.1", (None, None, None, None)),
        ] {
            let got = PARSER.parse(ua);
            let want = ParsedUserAgent {
                platform,
                browser,
                version: version.map(str::to_string),
                language: language.map(str::to_string),
            };
            assert_eq!(got, want, "user agent {ua:?}");
        }
    }

    #[test]
    fn user_agent_object() {
        let ua = UserAgent::new(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        );
        assert!(ua.is_truthy());
        assert_eq!(ua.platform, Some("windows"));
        assert_eq!(ua.browser, Some("chrome"));
        assert_eq!(ua.version.as_deref(), Some("120.0.0.0"));
        assert_eq!(ua.language, None);
        assert_eq!(ua.to_header(), ua.string);
        assert_eq!(ua.to_string(), ua.string);
        assert_eq!(format!("{ua:?}"), "<UserAgent 'chrome'/120.0.0.0>");

        let unknown = UserAgent::new("curl/8.0.1");
        assert!(!unknown.is_truthy());
        assert_eq!(format!("{unknown:?}"), "<UserAgent None/None>");

        // a WSGI environ instead of a string
        let mut environ = Object::new();
        environ.insert("HTTP_USER_AGENT".to_string(), Value::from("Mozilla/5.0 (X11) Firefox/121.0"));
        let from_env = UserAgent::from_environ(&environ);
        assert_eq!(from_env.browser, Some("firefox"));
        assert_eq!(from_env.platform, Some("linux"));

        // an environ without the key: empty string
        let empty = UserAgent::from_environ(&Object::new());
        assert_eq!(empty.string, "");
        assert!(!empty.is_truthy());
        assert_eq!(format!("{empty:?}"), "<UserAgent None/None>");
    }
}
