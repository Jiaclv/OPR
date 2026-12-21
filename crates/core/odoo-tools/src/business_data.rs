//! Port of `odoo/tools/business_data.py` (unit: tools-g).
//!
//! `split_vat`, `get_flag`, `mod10r` and `street_split`.
//!
//! The two address regexes of `street_split` use lookaheads, a tempered token
//! and a conditional group (`(?(comma)|...)`), which the `regex` crate does
//! not support. They are ported as hand-written matchers that reproduce the
//! Python engine's backtracking order exactly (lazy street, greedy
//! separators, optional groups tried before absent ones); see the module
//! tests, whose expectations come from the Python implementation.

// The module uses no `odoo` types (the prelude glob import would warn).

use indexmap::IndexMap;

/// `NO_FLAG_COUNTRIES` from `odoo.addons.base.models.res_country` (imported at
/// call time in Python to avoid a circular import). Data, not logic.
const NO_FLAG_COUNTRIES: [&str; 3] = ["AQ", "SJ", "XI"];

/// Offset between `A` and the Regional Indicator Symbol Letter A
/// (`_REGIONAL_INDICATOR_OFFSET`).
const REGIONAL_INDICATOR_OFFSET: u32 = 0x1F1E6 - ('A' as u32);

/// `split_vat(vat, default_country_code='')`: return the country code and the
/// VAT number without country prefix.
///
/// Uses the provided default country code when available. Otherwise extracts
/// the country code from the VAT prefix if present. Uses stdnum when possible
/// for normalization; falls back to simple prefix stripping.
pub fn split_vat(vat: &str, default_country_code: &str) -> (String, String) {
    let mut country_code = if !default_country_code.is_empty() {
        default_country_code.to_string()
    } else {
        // vat[:2] if vat and vat[:2].isalpha()
        let prefix: String = vat.chars().take(2).collect();
        if prefix.chars().count() == 2 && prefix.chars().all(|c| c.is_alphabetic()) {
            prefix
        } else {
            String::new()
        }
    };
    country_code = country_code.to_uppercase();

    if vat.is_empty() || vat == "/" || vat == "na" || vat == "NA" {
        return (country_code, String::new());
    }

    let excluded_country_codes = ["CH", "RO", "RS", "SM", "US"];

    // Try stdnum normalization. Some countries (e.g. 'SM') are not fully
    // supported by stdnum VAT modules and may fail normalization, so we skip
    // compact and use simple prefix stripping.
    if !country_code.is_empty() && !excluded_country_codes.contains(&country_code.as_str()) {
        todo!(
            "TODO(port): business_data.py:62 uses stdnum get_cc_module({country_code}, 'vat').compact(vat) \
             (third-party VAT validation library, not in the Odoo source)"
        );
    }

    // Normalize VAT (Remove spaces, dots, and hyphens from the VAT number and
    // convert it to uppercase)
    let vat = vat.chars().filter(|c| !matches!(c, ' ' | '.' | '-')).collect::<String>().to_uppercase();

    // Fallback: strip prefix
    let vat = if country_code.is_empty() { vat } else { vat.strip_prefix(&country_code).unwrap_or(&vat).to_string() };

    (country_code, vat)
}

/// `get_flag(country_code)`: get the emoji representing the flag linked to the
/// country code.
///
/// This emoji is composed of the two regional indicator emoji of the country
/// code.
pub fn get_flag(country_code: &str) -> String {
    // Python: re.fullmatch(r'[A-Z]{2}', country_code)
    let is_two_letters = country_code.len() == 2 && country_code.chars().all(|c| c.is_ascii_uppercase());
    if !is_two_letters || NO_FLAG_COUNTRIES.contains(&country_code) {
        return String::new();
    }
    country_code
        .chars()
        .map(|c| char::from_u32(REGIONAL_INDICATOR_OFFSET + u32::from(c)).unwrap())
        .collect()
}

/// `mod10r(number)`: the same number completed with the recursive mod10 key.
pub fn mod10r(number: &str) -> String {
    let codec = [0, 9, 4, 6, 8, 2, 7, 1, 3, 5];
    let mut report = 0usize;
    for digit in number.chars() {
        if digit.is_ascii_digit() {
            report = codec[(usize::from(digit as u8 - b'0') + report) % 10];
        }
    }
    format!("{number}{}", (10 - report) % 10)
}

// ---------------------------------------------------------------------------
// street_split: the two `_ADDRESS_REGEXES`, hand-rolled
// ---------------------------------------------------------------------------

/// Is `c` in the character class `[a-zA-Z0-9/-]` (the building-number tail)?
fn is_building_number_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '/' || c == '-'
}

/// Python `\s` (Unicode whitespace).
fn is_py_space(c: char) -> bool {
    c.is_whitespace()
}

/// Length of the whitespace run starting at `pos` (`\s*`, greedy).
fn ws_run(chars: &[char], pos: usize) -> usize {
    let mut run = 0;
    while pos + run < chars.len() && is_py_space(chars[pos + run]) {
        run += 1;
    }
    run
}

/// Python `$` (matches at the end of the string, or just before a trailing
/// newline).
fn at_dollar(chars: &[char], pos: usize) -> bool {
    pos == chars.len() || (pos + 1 == chars.len() && chars[pos] == '\n')
}

/// First position where the tempered token `(?:(?!\s*,\s*|\s+-\s+).)+` cannot
/// consume the character: a position from which a `\s*,\s*` or a `\s+-\s+`
/// match starts. `chars.len()` when there is none, i.e. the token consumes
/// everything.
fn first_stop_position(chars: &[char]) -> usize {
    let len = chars.len();
    let mut stop = len;
    // `\s*,\s*` starting at p: p followed only by whitespace up to a comma.
    // Every comma at c forbids the run from the start of the whitespace run
    // preceding it.
    for (i, c) in chars.iter().enumerate() {
        if *c == ',' {
            let mut zone = i;
            while zone > 0 && is_py_space(chars[zone - 1]) {
                zone -= 1;
            }
            stop = stop.min(zone);
        }
    }
    // `\s+-\s+` starting at p: at least one whitespace before a hyphen that is
    // itself followed by whitespace.
    for (i, c) in chars.iter().enumerate() {
        if *c == '-' && i + 1 < len && is_py_space(chars[i + 1]) {
            let mut zone = i;
            while zone > 0 && is_py_space(chars[zone - 1]) {
                zone -= 1;
            }
            if zone < i {
                // the run must start before the hyphen (non-empty `\s+`)
                stop = stop.min(zone);
            }
        }
    }
    stop
}

/// A match of the first regex: building number at the start of the string.
struct AddressMatch {
    street: String,
    building_number: String,
    door_number: Option<String>,
}

/// The door group `\s*[-,/]\s*(?P<door_number>(?=.*\d)(?:(?!\s*,\s*|\s+-\s+).)+)`
/// followed by `$` (regex 1). Mirrors the engine's separator backtracking
/// (both `\s*` greedy).
fn try_sep_door_anchored(chars: &[char], pos: usize) -> Option<String> {
    let len = chars.len();
    for w1 in (0..=ws_run(chars, pos)).rev() {
        let sep_pos = pos + w1;
        if sep_pos >= len || !matches!(chars[sep_pos], '-' | ',' | '/') {
            continue;
        }
        let after = sep_pos + 1;
        for w2 in (0..=ws_run(chars, after)).rev() {
            let rest = &chars[after + w2..];
            // `(?=.*\d)`: a digit anywhere in the remaining string.
            if rest.is_empty() || !rest.iter().any(char::is_ascii_digit) {
                continue;
            }
            // The tempered token consumes everything up to the first stop
            // position; `$` then requires the door to reach the end of the
            // string, so the door can only match when there is no stop
            // position at all (one at `len - 1` is impossible: a comma zone
            // starts at the comma itself and a hyphen zone needs a following
            // whitespace).
            if first_stop_position(rest) < rest.len() {
                continue;
            }
            return Some(rest.iter().collect());
        }
    }
    None
}

/// The same door group without the trailing `$` (regex 2): the door is the
/// tempered run up to the first stop position.
fn try_sep_door_unanchored(chars: &[char], pos: usize) -> Option<String> {
    let len = chars.len();
    for w1 in (0..=ws_run(chars, pos)).rev() {
        let sep_pos = pos + w1;
        if sep_pos >= len || !matches!(chars[sep_pos], '-' | ',' | '/') {
            continue;
        }
        let after = sep_pos + 1;
        for w2 in (0..=ws_run(chars, after)).rev() {
            let rest = &chars[after + w2..];
            if rest.is_empty() || !rest.iter().any(char::is_ascii_digit) {
                continue;
            }
            let run = first_stop_position(rest);
            if run == 0 {
                // the `+` of the tempered token needs at least one character
                continue;
            }
            return Some(rest[..run].iter().collect());
        }
    }
    None
}

/// The first `_ADDRESS_REGEXES` pattern:
/// `^(?P<building_number>[0-9][a-zA-Z0-9/-]*)[,\s]+(?P<street>.*?)
/// (?:\s*[-,/]\s*(?P<door_number>...))?$` (DOTALL).
fn match_address_regex_1(chars: &[char]) -> Option<AddressMatch> {
    if chars.is_empty() || !chars[0].is_ascii_digit() {
        return None;
    }
    let mut bn_end = 1;
    while bn_end < chars.len() && is_building_number_char(chars[bn_end]) {
        bn_end += 1;
    }
    let building_number: String = chars[..bn_end].iter().collect();
    // `[,\s]+` (greedy, backtracked from the longest run)
    let mut run_end = bn_end;
    while run_end < chars.len() && (chars[run_end] == ',' || is_py_space(chars[run_end])) {
        run_end += 1;
    }
    if run_end == bn_end {
        return None;
    }
        for sep_len in (1..=run_end - bn_end).rev() {
            let base = bn_end + sep_len;
            // `(?P<street>.*?)` lazy: the shortest street first
            for l in 0..=chars.len() - base {
                let p = base + l;
                // the optional door group is tried first (greedy `?`)
                if let Some(door) = try_sep_door_anchored(chars, p) {
                return Some(AddressMatch {
                    street: chars[base..p].iter().collect(),
                    building_number: building_number.clone(),
                    door_number: Some(door),
                });
            }
            // then the group absent, and `$` must match
            if at_dollar(chars, p) {
                return Some(AddressMatch {
                    street: chars[base..p].iter().collect(),
                    building_number: building_number.clone(),
                    door_number: None,
                });
            }
        }
    }
    None
}

/// The second `_ADDRESS_REGEXES` pattern:
/// `^(?P<street>.*?)\s*(?P<comma>,)?\s*(?P<building_number>...)?
/// (?(comma)|(?=\s+[,-/]|\s*$))(?:\s*[-,/]\s*(?P<door_number>...))?$`
/// (DOTALL, not anchored at the end).
fn match_address_regex_2(chars: &[char]) -> Option<AddressMatch> {
    let len = chars.len();
    for l in 0..=len {
        let pos = l;
        for w1 in (0..=ws_run(chars, pos)).rev() {
            let p1 = pos + w1;
            // `(?P<comma>,)?`: try the comma first (greedy `?`)
            let mut comma_options = Vec::with_capacity(2);
            if chars.get(p1) == Some(&',') {
                comma_options.push(true);
            }
            comma_options.push(false);
            for comma in comma_options {
                let p2 = p1 + usize::from(comma);
                for w2 in (0..=ws_run(chars, p2)).rev() {
                    let p3 = p2 + w2;
                    // `(?P<building_number>[0-9][a-zA-Z0-9/-]*)?`: try the
                    // longest match first, then shorter ones, then absent
                    let mut bn_ends = Vec::new();
                    if chars.get(p3).is_some_and(char::is_ascii_digit) {
                        let mut end = p3 + 1;
                        while end < len && is_building_number_char(chars[end]) {
                            end += 1;
                        }
                        bn_ends.extend((p3 + 1..=end).rev());
                    }
                    bn_ends.push(p3); // group absent
                    for p4 in bn_ends {
                        // `(?(comma)|(?=\s+[,-/]|\s*$))`
                        let conditional_ok = if comma {
                            true
                        } else {
                            let run = ws_run(chars, p4);
                            let sep_ahead = run > 0
                                && p4 + run < len
                                && matches!(chars[p4 + run], ',' | '-' | '/');
                            let end_ahead = chars[p4..].iter().all(|c| is_py_space(*c));
                            sep_ahead || end_ahead
                        };
                        if !conditional_ok {
                            continue;
                        }
                        // the optional door group, then the pattern ends
                        let door = try_sep_door_unanchored(chars, p4);
                        return Some(AddressMatch {
                            street: chars[..l].iter().collect(),
                            building_number: chars[p3..p4].iter().collect(),
                            door_number: door,
                        });
                    }
                }
            }
        }
    }
    // Unreachable: at `l = len` the street consumes everything and `\s*$`
    // matches on the empty remainder.
    None
}

/// `street_split(street)`: split a street address into its name, building
/// number and door number (a `dict[str, str]` in Python).
pub fn street_split(street: &str) -> IndexMap<String, String> {
    let chars: Vec<char> = street.chars().collect();
    let m = match_address_regex_1(&chars).or_else(|| match_address_regex_2(&chars));
    let (street_name, street_number, street_number2) = match m {
        Some(m) => (m.street, m.building_number, m.door_number.unwrap_or_default()),
        None => (String::new(), String::new(), String::new()),
    };
    [
        ("street_name", street_name),
        ("street_number", street_number),
        ("street_number2", street_number2),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_string(), v.trim().to_string()))
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use indexmap::IndexMap;

    fn expected(street_name: &str, street_number: &str, street_number2: &str) -> IndexMap<String, String> {
        [
            ("street_name", street_name),
            ("street_number", street_number),
            ("street_number2", street_number2),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
    }

    /// Expectations generated with the Python implementation of
    /// `odoo.tools.business_data.street_split`.
    #[test]
    fn street_split_matches_python() {
        for (input, want) in [
            ("Rue des Palais 32, 1010", expected("Rue des Palais 32", "1010", "")),
            ("Chaussee de Namur 32/1, 5003", expected("Chaussee de Namur 32/1", "5003", "")),
            ("Av. Grégoire 55, B-1390", expected("Av. Grégoire 55", "", "")),
            ("Ploegsteertse Baan, 149", expected("Ploegsteertse Baan", "149", "")),
            ("Av. des Rois 55 - B-1390", expected("Av. des Rois", "55", "B-1390")),
            ("Kerkstraat 5", expected("Kerkstraat", "5", "")),
            ("Main Street", expected("Main Street", "", "")),
            ("5 Main Street, Apt 3", expected("Main Street", "5", "Apt 3")),
            ("Stationweg 12-14, 1234 AB", expected("Stationweg 12-14", "1234", "")),
            ("Chaussée de Namur 12, B-1400", expected("Chaussée de Namur 12", "", "")),
            ("Hauptstraße 25/2", expected("Hauptstraße", "25/2", "")),
            ("1 rue de la paix", expected("rue de la paix", "1", "")),
            ("Via Roma 12, Scala B, 20121", expected("Via Roma 12", "", "")),
            ("27 Rue Klaas", expected("Rue Klaas", "27", "")),
            ("Rue 8 mai 1945, 12, 1400", expected("Rue 8 mai 1945", "12", "1400")),
            ("Nordstraße 7/3, 1010 Wien", expected("Nordstraße 7/3", "1010", "")),
            ("Avenue Louise 178, 1050 Bruxelles", expected("Avenue Louise 178", "1050", "")),
            ("12, Rue des Lilas", expected("Rue des Lilas", "12", "")),
            ("test street", expected("test street", "", "")),
            ("", expected("", "", "")),
            ("42", expected("", "42", "")),
            ("Weinberggasse 45/7/8", expected("Weinberggasse", "45/7/8", "")),
            ("Sint-Pieters-Weg 30 / 2", expected("Sint-Pieters-Weg", "30", "2")),
            ("Calle Mayor 15, 3º B, 28013", expected("Calle Mayor 15", "3", "")),
            ("Baker Street 221B", expected("Baker Street", "221B", "")),
            ("Zuidlaan 63 bus 4, 1040", expected("Zuidlaan 63 bus 4", "1040", "")),
            ("High Street 10- 12", expected("High Street 10-", "12", "")),
        ] {
            let got = street_split(input);
            assert_eq!(got, want, "input {input:?}");
        }
    }

    #[test]
    fn mod10r_matches_python() {
        for (input, want) in [
            ("102", "1029"),
            ("1234567890", "12345678903"),
            ("0", "00"),
            ("CH9300762011623852957", "CH93007620116238529579"),
            ("a1b2", "a1b21"),
        ] {
            assert_eq!(mod10r(input), want, "input {input:?}");
        }
    }

    #[test]
    fn flags() {
        assert_eq!(get_flag("BE"), "🇧🇪");
        assert_eq!(get_flag("US"), "🇺🇸");
        // not a two-uppercase-letter code
        assert_eq!(get_flag("be"), "");
        assert_eq!(get_flag("B"), "");
        assert_eq!(get_flag("BEL"), "");
        assert_eq!(get_flag(""), "");
        // countries without a flag emoji
        assert_eq!(get_flag("AQ"), "");
        assert_eq!(get_flag("SJ"), "");
        assert_eq!(get_flag("XI"), "");
    }

    #[test]
    fn split_vat_fallback_paths() {
        // empty / placeholder VAT numbers
        assert_eq!(split_vat("", "BE"), ("BE".to_string(), String::new()));
        assert_eq!(split_vat("/", ""), (String::new(), String::new()));
        assert_eq!(split_vat("na", "FR"), ("FR".to_string(), String::new()));
        // the country code still comes from the prefix of the placeholder
        assert_eq!(split_vat("NA", ""), ("NA".to_string(), String::new()));
        assert_eq!(split_vat("na", ""), ("NA".to_string(), String::new()));
        // countries excluded from stdnum: simple prefix stripping
        assert_eq!(split_vat("CHE-116.281.010", ""), ("CH".to_string(), "E116281010".to_string()));
        assert_eq!(split_vat("RO123456", ""), ("RO".to_string(), "123456".to_string()));
        assert_eq!(split_vat("12 345.678-9", "US"), ("US".to_string(), "123456789".to_string()));
        // prefix kept when there is no country code
        assert_eq!(split_vat("12 345.678-9", ""), (String::new(), "123456789".to_string()));
        // the country code is upper-cased and taken from the default
        assert_eq!(split_vat("123456", "ro"), ("RO".to_string(), "123456".to_string()));
    }
}
