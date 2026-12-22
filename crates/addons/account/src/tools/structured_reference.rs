//! Port of `odoo/addons/account/tools/structured_reference.py` (unit
//! account-tools-structured_reference): sanitize, format and validate
//! structured payment references for the SEPA countries Odoo supports here
//! (ISO 11649, Belgium, Denmark, Finland, Norway/Sweden, the Netherlands and
//! Slovenia).
//!
//! The Python file imports three `python-stdnum` modules; there is no Rust
//! equivalent crate in the dependency set, so the algorithm definitions of
//! `stdnum.luhn`, `stdnum.iso7064.mod_97_10` and `stdnum.iso11649` are
//! translated below into the local `stdnum` module (algorithms ported from
//! python-stdnum, LGPL-3+ — a translation, not a dependency).
//!
//! Not ported (no Rust equivalent needed): the `re`/`itertools` imports.

use std::sync::{Arc, LazyLock};

// every ported file starts with the prelude, even this pure-logic one that
// touches no `Value`
#[allow(unused_imports)]
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use regex::Regex;

// ---------------------------------------------------------------------------
// stdnum algorithms ported from python-stdnum (LGPL-3+)
// ---------------------------------------------------------------------------

/// The three `python-stdnum` modules `structured_reference.py` imports
/// (`stdnum.iso11649`, `stdnum.luhn` and `stdnum.iso7064.mod_97_10`), each
/// translated from the python-stdnum algorithm definitions.
pub mod stdnum {
    /// `stdnum.luhn` — the Luhn mod 10 checksum.
    pub mod luhn {
        /// `_luhn_sum(digit, alt)` (stdnum/luhn.py): the digit, doubled when
        /// `alt`, reduced to the sum of its decimal digits.
        fn _luhn_sum(digit: u32, alt: bool) -> u32 {
            let digit = if alt { digit * 2 } else { digit };
            digit / 10 + digit % 10
        }

        /// `checksum(number)`: the Luhn sum over the digits — every second
        /// digit from the right is doubled — modulo 10. A number that carries
        /// its check digit is valid when this is 0. `None` when `number` has
        /// a non-digit character (Python's `int(n)` raises `ValueError`).
        pub fn checksum(number: &str) -> Option<u32> {
            let mut total = 0u32;
            for (i, n) in number.chars().rev().enumerate() {
                let digit = n.to_digit(10)?;
                total += _luhn_sum(digit, i % 2 == 1);
            }
            Some(total % 10)
        }

        /// `calc_check_digit(number)`: the Luhn check digit to append.
        pub fn calc_check_digit(number: &str) -> Option<String> {
            checksum(&format!("{number}0")).map(|cs| ((10 - cs) % 10).to_string())
        }

        /// `compact(number)` (`stdnum.utils.clean(number, ' -')` + strip):
        /// the number without the separators stdnum allows (spaces and
        /// hyphens).
        pub fn compact(number: &str) -> String {
            number.replace([' ', '-'], "").trim().to_string()
        }

        /// `is_valid(number)`: whether the number carries a correct Luhn
        /// check digit.
        pub fn is_valid(number: &str) -> bool {
            let number = compact(number);
            !number.is_empty() && number.chars().all(|c| c.is_ascii_digit()) && checksum(&number) == Some(0)
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            /// The classic Luhn number, with and without separators.
            #[test]
            fn classic_luhn_number() {
                assert!(is_valid("79927398713"));
                assert!(!is_valid("79927398710"));
                assert_eq!(calc_check_digit("7992739871").as_deref(), Some("3"));
                assert!(is_valid("7992 7398-713 "));
            }

            /// Non-digits and empty strings are not valid Luhn numbers.
            #[test]
            fn rejects_non_digits() {
                assert!(!is_valid(""));
                assert!(!is_valid("   "));
                assert!(!is_valid("7992739871x"));
            }

            /// The check digits Odoo's validators rely on.
            #[test]
            fn odoo_vectors() {
                assert!(is_valid("1234567897"));
                assert!(!is_valid("1234567898"));
                assert!(is_valid("000000001234566"));
            }
        }
    }

    /// `stdnum.iso7064` — the ISO 7064 checksum family; only Mod 97-10 is
    /// used here.
    pub mod iso7064 {
        /// `stdnum.iso7064.mod_97_10` — the ISO 7064 Mod 97-10 check (the
        /// check of IBAN and of ISO 11649).
        pub mod mod_97_10 {
            /// `_convert(number)`: the value of the number as a decimal digit
            /// string — each letter becomes its base-36 value (A=10 .. Z=35,
            /// two digits), digits stay (stdnum/iso7064/mod_97_10.py).
            /// `None` when `number` has a non-alphanumeric character
            /// (Python's `int(char, 36)` raises `ValueError`).
            fn _convert(number: &str) -> Option<String> {
                let mut out = String::with_capacity(number.len() + 8);
                for char in number.chars() {
                    match char.to_digit(36) {
                        Some(value) if value <= 9 => out.push(char),
                        Some(value) => out.push_str(&value.to_string()),
                        None => return None,
                    }
                }
                Some(out)
            }

            /// The value of a converted digit string modulo 97, folded digit
            /// by digit (the number can be arbitrarily long).
            fn _value_mod_97(converted: &str) -> u32 {
                converted
                    .chars()
                    .fold(0u32, |acc, c| (acc * 10 + c.to_digit(10).unwrap_or(0)) % 97)
            }

            /// `checksum(number)`: `(98 - value) % 97`. The number is valid
            /// when this is 0 (its value is congruent to 1 modulo 97).
            /// `None` on a non-alphanumeric character.
            pub fn checksum(number: &str) -> Option<u32> {
                _convert(number).map(|converted| (98 - _value_mod_97(&converted)) % 97)
            }

            /// `calc_check_digits(number)`: the two check digits to append
            /// to `number`.
            pub fn calc_check_digits(number: &str) -> Option<String> {
                checksum(&format!("{number}00")).map(|cs| format!("{cs:0>2}"))
            }

            /// `is_valid(number)`: whether the number passes the Mod 97-10
            /// check.
            pub fn is_valid(number: &str) -> bool {
                checksum(number) == Some(0)
            }

            #[cfg(test)]
            mod tests {
                use super::*;

                /// The check digits of the reference part of the Odoo test
                /// vector `RF18539007547034`.
                #[test]
                fn check_digits_of_the_odoo_reference() {
                    assert_eq!(calc_check_digits("539007547034RF").as_deref(), Some("18"));
                }

                /// A number carrying its check digits passes; one with a
                /// corrupted check digit does not. The check is on the
                /// rearranged form (like an IBAN: the `RFxx` header of an
                /// RFCredRef moves to the end before this check — the
                /// `iso11649` module does that comparison itself).
                #[test]
                fn validates_check_digits() {
                    assert!(is_valid("539007547034RF18"));
                    assert!(!is_valid("539007547034RF19"));
                }

                /// Non-alphanumeric characters have no base-36 value.
                #[test]
                fn rejects_non_alphanumeric() {
                    assert!(checksum("RF18-5390").is_none());
                    assert!(checksum("RF18 5390").is_none());
                }
            }
        }
    }

    /// `stdnum.iso11649` — the ISO 11649 Structured Creditor Reference
    /// (RFCredRef): `RF` + 2 check digits + the creditor reference.
    pub mod iso11649 {
        /// `stdnum.iso11649.compact`: the number without separators, upper
        /// cased (`stdnum.utils.clean` + strip + upper).
        pub fn compact(number: &str) -> String {
            number.replace([' ', '-'], "").trim().to_uppercase()
        }

        /// `calc_check_digits(number)`: the check digits that turn the
        /// creditor reference `number` into a valid RFCredRef.
        pub fn calc_check_digits(number: &str) -> Option<String> {
            super::iso7064::mod_97_10::calc_check_digits(&format!("{number}RF"))
        }

        /// `validate(number)`: the compacted RFCredRef, or why it is not
        /// one. The reference starts with `RF`, is at least 5 characters
        /// long (`RF` + the two check digits + at least one reference
        /// character) and its remainder is alphanumeric; the check digits
        /// then must be the ones Mod 97-10 computes for the reference part.
        pub fn validate(number: &str) -> Result<String, &'static str> {
            let number = compact(number);
            if !number.starts_with("RF") {
                return Err("InvalidFormat: an RFCredRef starts with RF");
            }
            if number.len() < 5 || !number[2..].chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err("InvalidFormat: the reference is too short or has invalid characters");
            }
            if !number[2..4].chars().all(|c| c.is_ascii_digit()) {
                return Err("InvalidFormat: the check digits are not digits");
            }
            let check_digits =
                calc_check_digits(&number[4..]).ok_or("InvalidFormat: invalid characters in the reference")?;
            if number[2..4] != check_digits {
                return Err("InvalidChecksum: the check digits do not match the reference");
            }
            Ok(number)
        }

        /// `is_valid(number)`: whether the number is a valid RFCredRef.
        pub fn is_valid(number: &str) -> bool {
            validate(number).is_ok()
        }

        /// `format(number, separator=' ')`: the RFCredRef in the standard
        /// presentation — groups of 4 characters separated by `separator`.
        pub fn format(number: &str, separator: &str) -> String {
            let number = compact(number);
            number
                .as_bytes()
                .chunks(4)
                .map(|chunk| std::str::from_utf8(chunk).unwrap_or_default())
                .collect::<Vec<_>>()
                .join(separator)
        }

        #[cfg(test)]
        mod tests {
            use super::*;

            /// The Odoo test vector, and its corrupted / mislaid variants
            /// (account/tests/test_structured_reference.py:22-31).
            #[test]
            fn odoo_vectors() {
                assert!(is_valid("RF18 5390 0754 7034"));
                assert!(is_valid("RF18539007547034"));
                assert!(is_valid("RF18000000000539007547034"));
                assert!(!is_valid("18539007547034RF"));
                assert!(!is_valid("RF17539007547034"));
            }

            /// Check digit generation agrees with validation.
            #[test]
            fn calc_check_digits_round_trip() {
                assert_eq!(calc_check_digits("539007547034").as_deref(), Some("18"));
                assert!(is_valid(&format!(
                    "RF{}539007547034",
                    calc_check_digits("539007547034").unwrap()
                )));
            }

            /// The standard presentation groups the characters in fours.
            #[test]
            fn standard_format() {
                assert_eq!(format("RF18539007547034", " "), "RF18 5390 0754 7034");
                assert_eq!(format("RF18539007547034", "-"), "RF18-5390-0754-7034");
            }

            /// References without the RF prefix, too short references and
            /// non-alphanumeric references are not RFCredRefs.
            #[test]
            fn rejects_other_shapes() {
                assert!(!is_valid("XY18539007547034"));
                assert!(!is_valid("RF18"));
                assert!(!is_valid("RF18/539007547034"));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Module regexes (structured_reference.py:15-16 and the validators)
// ---------------------------------------------------------------------------

/// `\s` — every whitespace character, wherever it appears.
static WHITESPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s").unwrap());
/// `\d{3}/\d{4}/\d{5}` — the digits of a Belgian structured communication;
/// the `+++`/`***` frame is matched separately (the Python pattern ends with
/// a backreference `\1` that the `regex` crate does not support).
static BELGIAN_DIGITS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{3}/\d{4}/\d{5}").unwrap());
/// `[+*/]` — the characters of the Belgian frame.
static BELGIAN_FRAME_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[+*/]").unwrap());
/// `(\d{10})(\d{2})` — a Belgian structured communication.
static BELGIAN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?<base>\d{10})(?<check>\d{2})").unwrap());
/// `\+?(?:71<(\d{15})|75<(\d{16}))\+\d{8}<` — a Danish payment reference.
static DANISH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\+?(?:71<(?<ref71>\d{15})|75<(?<ref75>\d{16}))\+\d{8}<").unwrap());
/// `(\d{1,19})(\d)` — a Finnish reference number and its check digit.
static FINNISH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?<base>\d{1,19})(?<check>\d)").unwrap());
/// `\d+` — a Norwegian/Swedish KID number.
static DIGITS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
/// `\d{7}` — a short Dutch reference with no check digit.
static DUTCH_SHORT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{7}").unwrap());
/// `\d{9,16}` — a Dutch reference with a check digit and a length code.
static DUTCH_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d{9,16}").unwrap());
/// `^(\d+)-(\d+)-(\d+)$` — the three numeric segments of a Slovenian SI01
/// reference.
static SLOVENIAN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?<p1>\d+)-(?<p2>\d+)-(?<p3>\d+)$").unwrap());

/// `re.fullmatch(re, text)`: the `regex` crate has no `fullmatch`; the
/// pattern is not anchored, so check the span here (the idiom of
/// `odoo_tools::partner_identifier_validation`).
fn regex_fullmatch(re: &Regex, text: &str) -> bool {
    re.find(text).map(|m| m.start() == 0 && m.end() == text.len()).unwrap_or(false)
}

// ---------------------------------------------------------------------------
// sanitize / format (structured_reference.py:8-30)
// ---------------------------------------------------------------------------

/// `sanitize_structured_reference(reference)` (structured_reference.py:8):
/// removes whitespace and specific characters from Belgian structured
/// references:
///
/// Example: ` RF18 1234 5678 9  ` -> `RF18123456789`
///          `+++020/3430/57642+++` -> `020343057642`
///          `***020/3430/57642***` -> `020343057642`
pub fn sanitize_structured_reference(reference: &str) -> String {
    let ref_ = WHITESPACE_RE.replace_all(reference, "").into_owned();
    // `re.fullmatch(r'(\+{3}|\*{3}|)\d{3}/\d{4}/\d{5}\1', ref)`: the frame
    // (empty, `+++` or `***`) must open and close the reference — the
    // trailing `\1` repeats the opening frame, which the `regex` crate
    // cannot express with a backreference, so the frames are tried in the
    // Python alternation order.
    let framed = ["+++", "***", ""].iter().any(|frame| {
        let Some(digits) = ref_.strip_prefix(frame) else {
            return false;
        };
        let Some(digits) = digits.strip_suffix(frame) else {
            return false;
        };
        regex_fullmatch(&BELGIAN_DIGITS_RE, digits)
    });
    if framed {
        BELGIAN_FRAME_RE.replace_all(&ref_, "").into_owned()
    } else {
        ref_
    }
}

/// `format_structured_reference_iso(number)` (structured_reference.py:20):
/// format a string into a Structured Creditor Reference.
///
/// The Creditor Reference is an international standard (ISO 11649).
/// Example: `123456789` -> `RF18 1234 5678 9`
pub fn format_structured_reference_iso(number: &str) -> String {
    // `mod_97_10.calc_check_digits(f"{number}RF")`
    let check_digits = stdnum::iso7064::mod_97_10::calc_check_digits(&format!("{number}RF")).unwrap_or_default();
    // `' '.join(''.join(x) for x in zip_longest(*[iter(str(number))]*4, fillvalue=''))`:
    // the number in groups of 4 characters.
    let groups: Vec<String> = number.chars().collect::<Vec<_>>().chunks(4).map(|chunk| chunk.iter().collect()).collect();
    format!("RF{check_digits} {}", groups.join(" "))
}

// ---------------------------------------------------------------------------
// Country validators (structured_reference.py:32-168)
// ---------------------------------------------------------------------------

/// `is_valid_structured_reference_iso(reference)` (structured_reference.py:32):
/// check whether the provided reference is a valid Structured Creditor
/// Reference (ISO).
///
/// :param reference: the reference to check
pub fn is_valid_structured_reference_iso(reference: &str) -> bool {
    let ref_ = sanitize_structured_reference(reference);
    stdnum::iso11649::is_valid(&ref_)
}

/// `is_valid_structured_reference_be(reference)` (structured_reference.py:40):
/// check whether the provided reference is a valid structured reference for
/// Belgium.
///
/// :param reference: the reference to check
pub fn is_valid_structured_reference_be(reference: &str) -> bool {
    let ref_ = sanitize_structured_reference(reference);
    let Some(caps) = BELGIAN_RE.captures(&ref_).filter(|_| regex_fullmatch(&BELGIAN_RE, &ref_)) else {
        return false;
    };
    let base = caps["base"].parse::<i64>().unwrap_or(0);
    let check = caps["check"].parse::<i64>().unwrap_or(0);
    base % 97 == check % 97
}

/// `is_valid_structured_reference_dk(reference)` (structured_reference.py:50):
/// check whether the provided reference is a valid structured reference for
/// Denmark. Example: +71<022646321691221+88655702<
///
/// :param reference: the reference to check
pub fn is_valid_structured_reference_dk(reference: &str) -> bool {
    let ref_ = sanitize_structured_reference(reference);
    let Some(caps) = DANISH_RE.captures(&ref_).filter(|_| regex_fullmatch(&DANISH_RE, &ref_)) else {
        return false;
    };
    // `payment_ref = match.group(1) or match.group(2)`
    let payment_ref = caps.name("ref71").or_else(|| caps.name("ref75")).map(|m| m.as_str()).unwrap_or_default();
    stdnum::luhn::is_valid(payment_ref)
}

/// `is_valid_structured_reference_fi(reference)` (structured_reference.py:64):
/// check whether the provided reference is a valid structured reference for
/// Finland.
///
/// :param reference: the reference to check
pub fn is_valid_structured_reference_fi(reference: &str) -> bool {
    let ref_ = sanitize_structured_reference(reference);
    let Some(caps) = FINNISH_RE.captures(&ref_).filter(|_| regex_fullmatch(&FINNISH_RE, &ref_)) else {
        return false;
    };
    let base = caps["base"].to_string();
    let check = caps["check"].parse::<i32>().unwrap_or(-1);
    // weights repeat 7, 3, 1 over the base digits, right to left
    let total: i32 = base
        .chars()
        .rev()
        .enumerate()
        .map(|(idx, val)| [7, 3, 1][idx % 3] * val.to_digit(10).unwrap_or(0) as i32)
        .sum();
    let check_digit = (10 - (total % 10)) % 10;
    check_digit == check
}

/// `is_valid_structured_reference_no_se(reference)` (structured_reference.py:77):
/// check whether the provided reference is a valid structured reference for
/// Norway or Sweden.
///
/// :param reference: the reference to check
pub fn is_valid_structured_reference_no_se(reference: &str) -> bool {
    let ref_ = sanitize_structured_reference(reference);
    regex_fullmatch(&DIGITS_RE, &ref_) && stdnum::luhn::is_valid(&ref_)
}

/// `is_valid_structured_reference_nl(reference)` (structured_reference.py:87):
/// check that a Dutch structured payment reference (betalingskenmerk)
/// follows the correct format.
///
/// Valid reference lengths:
/// - 7 digits: Simple reference with no check digit.
/// - 9-14 digits: Includes a check digit and a length code.
/// - 16 digits: Contains only a check digit, commonly used for wire transfers.
///
/// :param reference: the reference to check
/// :return: True if reference is a structured reference, False otherwise
pub fn is_valid_structured_reference_nl(reference: &str) -> bool {
    let sanitized_reference = sanitize_structured_reference(reference);

    if regex_fullmatch(&DUTCH_SHORT_RE, &sanitized_reference) {
        return true;
    }

    if !regex_fullmatch(&DUTCH_RE, &sanitized_reference) {
        return false;
    }

    if sanitized_reference.len() == 15 {
        return false;
    }

    let check = &sanitized_reference[0..1];
    let mut reference_to_check = sanitized_reference[1..].to_string();
    // sic, the Python name (structured_reference.py:111)
    let weigths = [2, 4, 8, 5, 10, 9, 7, 3, 6, 1];
    // `reference_to_check.zfill(16)[::-1]`: pad the reference to 16
    // characters with leading zeros, then weigh it right to left.
    while reference_to_check.len() < 16 {
        reference_to_check.insert(0, '0');
    }
    let reversed: Vec<char> = reference_to_check.chars().rev().collect();

    let total: i64 = reversed
        .iter()
        .enumerate()
        .map(|(index, digit)| digit.to_digit(10).unwrap_or(0) as i64 * weigths[index % weigths.len()])
        .sum();
    let mut computed_check = 11 - (total % 11);
    if computed_check == 11 {
        computed_check = 0;
    } else if computed_check == 10 {
        computed_check = 1;
    }

    computed_check.to_string() == check
}

/// `is_valid_structured_reference_si(reference)` (structured_reference.py:126):
/// validates a Slovenian structured reference using Model 01 (SI01).
///
/// Format: SI01 (P1-P2-P3)K
/// - Starts with 'SI01'
/// - P1, P2, P3 are numeric segments (max 20 digits total, up to 2 hyphens)
/// - K is a check digit calculated using MOD 11
///
/// :param reference: the reference to check
/// :return: True if reference is a structured reference, False otherwise
pub fn is_valid_structured_reference_si(reference: &str) -> bool {
    let mut sanitized_reference = sanitize_structured_reference(reference);

    if sanitized_reference.starts_with("SI01") {
        sanitized_reference = sanitized_reference[4..].to_string(); // Remove SI01
    } else {
        return false;
    }

    // Contains maximum of two hyphens
    if sanitized_reference.matches('-').count() > 2 {
        return false;
    }

    // Validate hyphenated parts using regex: 3 numeric parts (last ends with check digit)
    if !regex_fullmatch(&SLOVENIAN_RE, &sanitized_reference) {
        return false;
    }

    // Split into main digits and check digit
    let core = sanitized_reference.replace('-', "");
    if !core.chars().all(|c| c.is_ascii_digit()) || core.len() < 2 {
        return false;
    }

    let digits = &core[..core.len() - 1];
    let given_check_digit = &core[core.len() - 1..];

    // `weights = list(range(2, 14))[0:len(digits)]`
    let weights: Vec<i64> = (2..14).take(digits.len()).collect();
    let weighted_sum: i64 = digits
        .chars()
        .rev()
        .zip(weights.iter())
        .map(|(d, w)| d.to_digit(10).unwrap_or(0) as i64 * w)
        .sum();

    let mut expected_check_digit = 11 - (weighted_sum % 11);
    if expected_check_digit == 10 || expected_check_digit == 11 {
        expected_check_digit = 0;
    }

    given_check_digit == expected_check_digit.to_string()
}

// ---------------------------------------------------------------------------
// Dispatch (structured_reference.py:170-208)
// ---------------------------------------------------------------------------

/// `is_valid_structured_reference(reference)` (structured_reference.py:170):
/// check whether the provided reference is a valid structured reference.
/// This is currently supporting SEPA enabled countries. More specifically
/// countries covered by functions in this file. `None` (`reference or ''`)
/// is not a valid reference.
pub fn is_valid_structured_reference(reference: Option<&str>) -> bool {
    let reference = sanitize_structured_reference(reference.unwrap_or(""));
    !reference.is_empty()
        && (is_valid_structured_reference_be(&reference)
            || is_valid_structured_reference_dk(&reference)
            || is_valid_structured_reference_fi(&reference)
            || is_valid_structured_reference_no_se(&reference)
            || is_valid_structured_reference_si(&reference)
            || is_valid_structured_reference_nl(&reference)
            || is_valid_structured_reference_iso(&reference))
}

/// `is_valid_structured_reference_for_country(reference, country_code='')`
/// (structured_reference.py:189): check the validity of the reference's
/// structure for a specific country or ISO 11649 as a fallback.
///
/// :param reference: the reference to check
/// :param country_code: the country code to check against
/// :return: True if reference is a structured reference for the given
///          country or ISO 11649, False otherwise
pub fn is_valid_structured_reference_for_country(reference: Option<&str>, country_code: &str) -> bool {
    let reference = sanitize_structured_reference(reference.unwrap_or(""));
    // `check_per_country` (structured_reference.py:196-203)
    match country_code.to_uppercase().as_str() {
        "BE" => is_valid_structured_reference_be(&reference),
        "FI" => is_valid_structured_reference_fi(&reference),
        "NO" | "SE" => is_valid_structured_reference_no_se(&reference),
        "NL" => is_valid_structured_reference_nl(&reference),
        "SI" => is_valid_structured_reference_si(&reference),
        _ => is_valid_structured_reference_iso(&reference),
    }
}

/// The model classes of this file (empty: this module only provides free
/// functions).
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    Vec::new()
}

// ---------------------------------------------------------------------------
// Tests: the vectors of odoo/addons/account/tests/test_structured_reference.py
// (which run against the stdnum algorithms), verbatim, plus the examples of
// the docstrings.
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    /// sanitize_structured_reference (structured_reference.py:11-13).
    #[test]
    fn test_sanitize_structured_reference() {
        assert_eq!(sanitize_structured_reference(" RF18 1234 5678 9  "), "RF18123456789");
        assert_eq!(sanitize_structured_reference("+++020/3430/57642+++"), "020343057642");
        assert_eq!(sanitize_structured_reference("***020/3430/57642***"), "020343057642");
        // only a complete, balanced frame is stripped
        assert_eq!(sanitize_structured_reference("+++020/3430/57642***"), "+++020/3430/57642***");
        // whitespace alone is always removed
        assert_eq!(sanitize_structured_reference(" RF18 5390 0754 7034 "), "RF18539007547034");
    }

    /// format_structured_reference_iso (structured_reference.py:24).
    #[test]
    fn test_format_structured_reference_iso() {
        assert_eq!(format_structured_reference_iso("123456789"), "RF18 1234 5678 9");
        assert_eq!(format_structured_reference_iso("539007547034"), "RF18 5390 0754 7034");
    }

    /// test_structured_reference_iso (test_structured_reference.py:20-33).
    #[test]
    fn test_structured_reference_iso() {
        // Test a valid ISO 11649 creditor reference
        assert!(is_valid_structured_reference_iso(" RF18 5390 0754 7034 "));
        assert!(is_valid_structured_reference_iso(" RF18539007547034"));
        assert!(is_valid_structured_reference_iso("RF18000000000539007547034"));
        // Test invalid format: RF prefix at the end
        assert!(!is_valid_structured_reference_iso("18539007547034RF"));
        // Test invalid format: invalid check digits
        assert!(!is_valid_structured_reference_iso("RF17539007547034"));
        // Test with an invalid BE reference format
        assert!(!is_valid_structured_reference_be("RF18539007547034-OTHER-RANDOM-STUFF"));
    }

    /// test_structured_reference_be (test_structured_reference.py:35-50).
    #[test]
    fn test_structured_reference_be() {
        assert!(is_valid_structured_reference_be(" +++020/3430/57642+++"));
        assert!(is_valid_structured_reference_be("***020/3430/57642*** "));
        // Not a valid reference (only 10 digits)
        assert!(is_valid_structured_reference_be(" 020343057642"));
        assert!(is_valid_structured_reference_be("020/3430/57642"));
        assert!(is_valid_structured_reference_be("020343053497"));
        // Test invalid format: incorrect frame
        assert!(!is_valid_structured_reference_be("***02/03430/57642***"));
        // Test invalid format: invalid check digits
        assert!(!is_valid_structured_reference_be("020343057641"));
        // Test with an invalid BE reference format
        assert!(!is_valid_structured_reference_be("020343053497-OTHER-RANDOM-STUFF"));
    }

    /// test_structured_reference_dk (test_structured_reference.py:52-75).
    #[test]
    fn test_structured_reference_dk() {
        assert!(is_valid_structured_reference_dk("+71<000000001234566+88655702<"));
        assert!(is_valid_structured_reference_dk(" 71<000000001234566+88655702< "));
        assert!(is_valid_structured_reference_dk("+75<0000000001234566+88655702<"));
        // Test invalid format: missing '<'
        assert!(!is_valid_structured_reference_dk("71<000000001234566+88655702"));
        // Test invalid format: missing '+'
        assert!(!is_valid_structured_reference_dk("+71<00000000123456688655702<"));
        // Test invalid format: 14 instead of 15
        assert!(!is_valid_structured_reference_dk("+71<12345678901234+88655702<"));
        // Test invalid format: 15 instead of 16
        assert!(!is_valid_structured_reference_dk("+75<123456789012345+88655702<"));
        // Test invalid format: checksum digit altered
        assert!(!is_valid_structured_reference_dk("+71<000000001234567+88655702<"));
        // Test invalid format: missing trailing digit in the 8-digit part
        assert!(!is_valid_structured_reference_dk("+71<000000001234566+8865570<"));
        // Test invalid format: extra suffix
        assert!(!is_valid_structured_reference_dk("+71<000000001234566+88655702<-EXTRA"));
    }

    /// test_structured_reference_fi (test_structured_reference.py:77-92).
    #[test]
    fn test_structured_reference_fi() {
        assert!(is_valid_structured_reference_fi("2023 0000 98"));
        assert!(is_valid_structured_reference_fi("2023000098"));
        assert!(is_valid_structured_reference_fi("00000000002023000098"));
        // Test invalid format: incorrect separators
        assert!(!is_valid_structured_reference_fi("2023/0000/98"));
        // Test invalid format: leading zeros are not removed
        assert!(!is_valid_structured_reference_fi("000000000002023000098"));
        // Test invalid format: invalid check digits
        assert!(!is_valid_structured_reference_fi("2023000095"));
        // Test with an invalid FI reference format
        assert!(!is_valid_structured_reference_fi("2023000098-OTHER-RANDOM-STUFF"));
    }

    /// test_structured_reference_no_se (test_structured_reference.py:94-107).
    #[test]
    fn test_structured_reference_no_se() {
        assert!(is_valid_structured_reference_no_se("1234 5678 97"));
        assert!(is_valid_structured_reference_no_se("1234567897"));
        assert!(is_valid_structured_reference_no_se("000001234567897"));
        // Test invalid format: incorrect separators
        assert!(!is_valid_structured_reference_no_se("1234/5678/97"));
        // Test invalid format: invalid check digits
        assert!(!is_valid_structured_reference_no_se("1234567898"));
        // Test with an invalid NO/SE reference format
        assert!(!is_valid_structured_reference_no_se("1234567897-OTHER-RANDOM-STUFF"));
    }

    /// test_structured_reference_si (test_structured_reference.py:109-131).
    #[test]
    fn test_structured_reference_si() {
        assert!(is_valid_structured_reference_si("SI01 25-20-85"));
        assert!(is_valid_structured_reference_si("  SI01 25  - 2 0-85  "));
        assert!(is_valid_structured_reference_si("SI01 19-1235-84505"));
        // Test invalid format: invalid check digits
        assert!(!is_valid_structured_reference_si("SI01 25-20-84"));
        assert!(!is_valid_structured_reference_si("SI01 19-1235-84504"));
        // Test invalid format: incorrect prefix
        assert!(!is_valid_structured_reference_si("SI02 25-20-85"));
        // Test invalid format: missing SI01 prefix
        assert!(!is_valid_structured_reference_si("0519123584503"));
        // Test invalid format: missing hyphens
        assert!(!is_valid_structured_reference_si("SI01 252085"));
        // Test invalid format: incorrect segment count
        assert!(!is_valid_structured_reference_si("SI01 25-2085"));
        assert!(!is_valid_structured_reference_si("SI01 25--20-85"));
        // Test invalid format: non-numeric segments
        assert!(!is_valid_structured_reference_si("SI01 ab-cd-ef"));
        // Test invalid format: missing check digit
        assert!(!is_valid_structured_reference_si("SI01 25-20-"));
        // Test invalid format: missing segments
        assert!(!is_valid_structured_reference_si("SI01"));
    }

    /// test_structured_reference_nl (test_structured_reference.py:133-162).
    #[test]
    fn test_structured_reference_nl() {
        assert!(is_valid_structured_reference_nl("1234567"));
        assert!(is_valid_structured_reference_nl("271234567"));
        assert!(is_valid_structured_reference_nl("42234567890123"));
        assert!(is_valid_structured_reference_nl("5000056789012345"));
        assert!(is_valid_structured_reference_nl("0123456788")); // Check of 123456788 == 11 then check = 0
        assert!(is_valid_structured_reference_nl("123456789107")); // Check of 23456789107 == 10 then check = 1
        // Test with spaces
        assert!(is_valid_structured_reference_nl("5 000 0567 8901 2345"));
        assert!(is_valid_structured_reference_nl("   5000056789012345   "));
        // Test invalid format: too short
        assert!(!is_valid_structured_reference_nl("123456"));
        // Test invalid format: 8 digits
        assert!(!is_valid_structured_reference_nl("12345678"));
        // Test invalid format: 15 digits
        assert!(!is_valid_structured_reference_nl("123456789012345"));
        // Test invalid format: too long
        assert!(!is_valid_structured_reference_nl("12345678901234567"));
        // Test invalid format: invalid check digit
        assert!(!is_valid_structured_reference_nl("4000056789012345"));
        // Test with an invalid NL reference format
        assert!(!is_valid_structured_reference_nl("5000056789012345-OTHER-RANDOM-STUFF"));
    }

    /// test_structured_reference (test_structured_reference.py:164-202):
    /// the union of the country validators.
    #[test]
    fn test_structured_reference() {
        // Test each country-specific reference type
        assert!(is_valid_structured_reference(Some(" RF18 5390 0754 7034 "))); // ISO
        assert!(is_valid_structured_reference(Some(" +++020/3430/57642+++"))); // BE
        assert!(is_valid_structured_reference(Some("***020/3430/57642*** "))); // BE
        assert!(is_valid_structured_reference(Some("+71<000000001234566+88655702<"))); // DK
        assert!(is_valid_structured_reference(Some("2023 0000 98"))); // FI
        assert!(is_valid_structured_reference(Some("1234 5678 97"))); // NO-SE
        assert!(is_valid_structured_reference(Some("SI01 25-20-85"))); // SI
        assert!(is_valid_structured_reference(Some("5000056789012345"))); // NL
        // Test same but without any space
        assert!(is_valid_structured_reference(Some(" RF18539007547034"))); // ISO
        assert!(is_valid_structured_reference(Some(" 020343057642"))); // BE
        assert!(is_valid_structured_reference(Some(" 71<000000001234566+88655702< "))); // DK
        assert!(is_valid_structured_reference(Some("2023000098"))); // FI
        assert!(is_valid_structured_reference(Some("1234567897"))); // NO-SE
        assert!(is_valid_structured_reference(Some("  SI01 25  - 2 0-85  "))); // SI
        assert!(is_valid_structured_reference(Some("5 000 0567 8901 2345"))); // NL
        // Test with leading zeros
        assert!(is_valid_structured_reference(Some("RF18000000000539007547034"))); // ISO
        assert!(is_valid_structured_reference(Some("00000000002023000098"))); // FI
        assert!(is_valid_structured_reference(Some("000001234567897"))); // NO-SE
        // Test invalid formats
        assert!(!is_valid_structured_reference(Some("18539007547034RF"))); // ISO
        assert!(!is_valid_structured_reference(Some("***02/03430/57642***"))); // BE
        assert!(!is_valid_structured_reference(Some("71<000000001234566+88655702"))); // DK
        assert!(!is_valid_structured_reference(Some("2023/0000/98"))); // FI
        assert!(!is_valid_structured_reference(Some("1234/5678/97"))); // NO-SE
        assert!(!is_valid_structured_reference(Some("0519123584503"))); // SI
        assert!(!is_valid_structured_reference(Some("(5)000 0567 8901 2345"))); // NL
        // Test with invalid check digits
        assert!(!is_valid_structured_reference(Some("RF17539007547034"))); // ISO
        assert!(!is_valid_structured_reference(Some("020343057641"))); // BE
        assert!(!is_valid_structured_reference(Some("+71<000000001234567+88655702<"))); // DK
        assert!(!is_valid_structured_reference(Some("2023000095"))); // FI
        assert!(!is_valid_structured_reference(Some("1234567898"))); // NO-SE
        assert!(!is_valid_structured_reference(Some("SI01 19-1235-84504"))); // SI
        assert!(!is_valid_structured_reference(Some("6000056789012345"))); // NL
        // an empty reference is not a valid structured reference
        assert!(!is_valid_structured_reference(Some("")));
        assert!(!is_valid_structured_reference(None));
    }

    /// test_structured_reference_for_country (test_structured_reference.py:204-217).
    #[test]
    fn test_structured_reference_for_country() {
        assert!(is_valid_structured_reference_for_country(Some("***020/3430/57642***"), "BE"));
        assert!(is_valid_structured_reference_for_country(Some("2023 0000 98"), "FI"));
        assert!(is_valid_structured_reference_for_country(Some("1234 5678 97"), "NO"));
        assert!(is_valid_structured_reference_for_country(Some("1234 5678 97"), "SE"));
        assert!(is_valid_structured_reference_for_country(Some("5000056789012345"), "NL"));
        assert!(is_valid_structured_reference_for_country(Some("SI01 25-20-85"), "SI"));
        // Test fallback to ISO 11649 for countries without a specific validator
        assert!(is_valid_structured_reference_for_country(Some("RF18 5390 0754 7034 "), "FR"));
        // Test an empty reference
        assert!(!is_valid_structured_reference_for_country(Some(""), ""));
    }

    /// The file defines no model: `defs()` stays empty.
    #[test]
    fn test_defs_is_empty() {
        assert!(defs().is_empty());
    }
}
