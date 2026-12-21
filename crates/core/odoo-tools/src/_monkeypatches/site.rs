//! Port of the `patch_codecs` part of `odoo/_monkeypatches/site.py`: some
//! charsets are known by Python under a different name, and the patch
//! registers the aliases in the `codecs` module:
//!
//! - `874` and `windows_874` are aliases of cp874
//! - iso-8859-8-i and iso-8859-8-e are aliased on iso-8859-8
//!   (https://bugs.python.org/issue18624)
//!
//! In Rust the equivalent surface is the encoding label lookup
//! (`encoding_rs::Encoding::for_label`): [`lookup_encoding`] wraps it with
//! the patch's aliases. The `patch_evented` half of the Python file (the
//! gevent running mode) has no Rust counterpart — the port is tokio-native —
//! and `babel.core.LOCALE_ALIASES['nb'] = 'nb_NO'` is inert here (the port's
//! locale parser carries no CLDR database).

use once_cell::sync::Lazy;
use regex::Regex;

/// `iso8859_8ie_re`: matches the iso-8859-8-e / iso-8859-8-i spellings
/// (case-insensitive, matched against the normalized name like the codecs
/// registry does).
static ISO8859_8IE_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?i)^iso[-_]?8859[-_]8[-_]?[ei]").unwrap());

/// `codecs.lookup(charset)` with the patch's aliases registered. `None` where
/// Python raises `LookupError` (unknown encoding).
///
/// Note: encoding_rs keeps the WHATWG distinction between ISO-8859-8 and
/// ISO-8859-8-I (Python's patch aliases both spellings onto the single
/// `iso8859_8` codec); their decoded output is the same.
pub fn lookup_encoding(charset: &str) -> Option<&'static encoding_rs::Encoding> {
    // The stdlib registry is already case-insensitive: try the label as given.
    if let Some(encoding) = encoding_rs::Encoding::for_label(charset.as_bytes()) {
        return Some(encoding);
    }
    // `encodings.normalize_encoding`: every non-alphanumeric becomes `_`.
    let normalized: String = charset
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    // the encoding_rs label table spells the names with dashes where the
    // Python codec names use underscores (`utf_8` → `utf-8`, ...)
    let dashed = normalized.replace('_', "-");
    if let Some(encoding) = encoding_rs::Encoding::for_label(dashed.as_bytes()) {
        return Some(encoding);
    }
    // encodings.aliases.aliases['874'] = aliases['windows_874'] = 'cp874'
    // (encoding_rs knows the codec only under its `windows-874` labels)
    if normalized == "874" || normalized == "windows_874" {
        return encoding_rs::Encoding::for_label(b"windows-874");
    }
    // codecs.register(...): iso-8859-8-i / iso-8859-8-e resolve as iso8859_8
    // (only spellings that are not encoding_rs labels end up here, e.g.
    // `iso88598e`)
    if ISO8859_8IE_RE.is_match(&normalized) {
        return encoding_rs::Encoding::for_label(b"iso-8859-8");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_labels_still_resolve() {
        assert_eq!(lookup_encoding("utf-8").map(|e| e.name()), Some("UTF-8"));
        // Python codec names use underscores; encoding_rs labels use dashes
        assert_eq!(lookup_encoding("UTF_8").map(|e| e.name()), Some("UTF-8"));
        assert_eq!(lookup_encoding("cp1252").map(|e| e.name()), Some("windows-1252"));
        assert_eq!(lookup_encoding("ISO-8859-8").map(|e| e.name()), Some("ISO-8859-8"));
        assert_eq!(lookup_encoding("iso-8859-8-i").map(|e| e.name()), Some("ISO-8859-8-I"));
        assert_eq!(lookup_encoding("windows-874").map(|e| e.name()), Some("windows-874"));
    }

    #[test]
    fn patch_aliases_resolve() {
        // aliases['874'] = aliases['windows_874'] = 'cp874'
        assert_eq!(lookup_encoding("874").map(|e| e.name()), Some("windows-874"));
        assert_eq!(lookup_encoding("windows_874").map(|e| e.name()), Some("windows-874"));
        // iso-8859-8-e / underscored spellings resolve as iso-8859-8
        assert_eq!(lookup_encoding("iso-8859-8-e").map(|e| e.name()), Some("ISO-8859-8"));
        assert_eq!(lookup_encoding("iso_8859_8_e").map(|e| e.name()), Some("ISO-8859-8"));
        assert_eq!(lookup_encoding("ISO_8859_8_I").map(|e| e.name()), Some("ISO-8859-8-I"));
        // a spelling that is neither a label nor a dashed label, but that the
        // patch's regex accepts (`iso[-_]?8859[-_]8[-_]?[ei]`)
        assert_eq!(lookup_encoding("iso8859_8e").map(|e| e.name()), Some("ISO-8859-8"));
        // the regex requires a separator before the `8`: `iso88598e` fails in
        // Python (LookupError) exactly like here
        assert!(lookup_encoding("iso88598e").is_none());
    }

    #[test]
    fn unknown_charset_is_none() {
        assert!(lookup_encoding("not-a-codec").is_none());
        assert!(lookup_encoding("").is_none());
    }
}
