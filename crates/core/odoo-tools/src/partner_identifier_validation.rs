//! Port of `odoo/tools/partner_identifier_validation.py` (unit: tools-e).
//!
//! Validators for country-specific identifiers that Odoo implements itself,
//! plus the call sites of `stdnum` validators. The `stdnum` validation
//! algorithms are not part of the Odoo source and have no Rust equivalent yet:
//! those call sites are `todo!()` helpers named `stdnum_*` (see the status
//! file for the list of countries needing a Rust `stdnum`).

use once_cell::sync::Lazy;
use regex::Regex;

use crate::mail::single_email_re_is_match;

/// `stdnum.exceptions.ValidationError` and its subclasses (`InvalidFormat`,
/// `InvalidChecksum`), the error type of every identifier validator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdentifierValidationError {
    /// `stdnum.exceptions.InvalidFormat`.
    InvalidFormat,
    /// `stdnum.exceptions.InvalidChecksum`.
    InvalidChecksum,
    /// Any other `stdnum.exceptions.ValidationError` (with its message).
    ValidationError(String),
}

impl std::fmt::Display for IdentifierValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IdentifierValidationError::InvalidFormat => f.write_str("InvalidFormat"),
            IdentifierValidationError::InvalidChecksum => f.write_str("InvalidChecksum"),
            IdentifierValidationError::ValidationError(msg) => f.write_str(msg),
        }
    }
}

impl std::error::Error for IdentifierValidationError {}

/// `Result` type of the identifier validators.
pub type ValidatorResult = Result<String, IdentifierValidationError>;

/// `NON_DIGIT_RE = re.compile(r'\D')`.
pub static NON_DIGIT_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\D").unwrap());
/// `AE_TIN_RE`: AE TIN is 10-digit.
static AE_TIN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{10}").unwrap());
/// `NL_KVK_RE`: KVK is 8-digit.
static NL_KVK_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{8}").unwrap());
/// `NL_OIN_RE`: OIN is 20-digit.
static NL_OIN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{20}").unwrap());
/// `TH_BRANCH_CODE_RE`: Thai branch code is 5-digit.
static TH_BRANCH_CODE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{5}").unwrap());
/// `PK_CN_RE`: PK consumer identification is a 13-digit CNIC.
static PK_CN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{13}").unwrap());
/// `SG_PEPPOL_PREFIX_RE`: prefixes of the Peppol scheme 0195 participant
/// identifiers: 'SGUEN'/'SGUXN' wrap a Singapore UEN (for businesses and
/// government bodies respectively) and have their remainder validated as such;
/// 'SGTST'/'SGGST' identify test participants and 'XXUID' is a universal
/// identifier (where 'XX' is an ISO 3166-1 alpha-2 country code, e.g. 'FRUID'
/// for France) whose remainder is not a UEN and is taken as-is.
static SG_PEPPOL_PREFIX_RE: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"(?<uen_prefix>SGUEN|SGUXN)|(?<other_prefix>SGTST|SGGST|[A-Z]{2}UID)").unwrap());
/// `AT_TIN_RE`: AT TIN is 9-digit.
static AT_TIN_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d{9}").unwrap());

/// `re.fullmatch` equivalent for the `regex` crate.
pub(crate) fn regex_fullmatch(re: &Regex, text: &str) -> bool {
    re.find(text)
        .map(|m| m.start() == 0 && m.end() == text.len())
        .unwrap_or(false)
}

/// `NON_DIGIT_RE.sub('', value)`.
pub fn strip_non_digits(value: &str) -> String {
    NON_DIGIT_RE.replace_all(value, "").into_owned()
}

// ===========================================================
// Validators when no library provides it (typically stdnum) =
// ===========================================================

/// `stdnum.sg.uen.validate` — the Singapore UEN format rules live in `stdnum`,
/// not in the Odoo source; no Rust equivalent yet.
fn stdnum_sg_uen_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifier_validation.py:67 stdnum SG UEN validation has no Rust equivalent yet")
}

/// `stdnum.at.businessid.validate` — no Rust equivalent yet.
fn stdnum_at_businessid_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifier_validation.py:111 stdnum AT Firmenbuchnummer validation has no Rust equivalent yet")
}

/// `stdnum.at.uid.is_valid` — no Rust equivalent yet.
fn stdnum_at_uid_is_valid(_value: &str) -> bool {
    todo!("TODO(port): partner_identifier_validation.py:113 stdnum AT UID validation has no Rust equivalent yet")
}

/// `stdnum.at.uid.compact` — no Rust equivalent yet.
fn stdnum_at_uid_compact(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifier_validation.py:114 stdnum AT UID compact has no Rust equivalent yet")
}

/// `stdnum.at.tin.compact` — no Rust equivalent yet.
fn stdnum_at_tin_compact(_value: &str) -> String {
    todo!("TODO(port): partner_identifier_validation.py:123 stdnum AT Steuernummer compact has no Rust equivalent yet")
}

/// `stdnum.at.tin.calc_check_digit` — no Rust equivalent yet.
fn stdnum_at_tin_calc_check_digit(_number: &str) -> String {
    todo!("TODO(port): partner_identifier_validation.py:126 stdnum AT Steuernummer check digit has no Rust equivalent yet")
}

/// `stdnum.hr.oib.validate` — no Rust equivalent yet.
fn stdnum_hr_oib_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifier_validation.py:136 stdnum HR OIB validation has no Rust equivalent yet")
}

/// `stdnum.ean.validate` — no Rust equivalent yet.
fn stdnum_ean_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifier_validation.py:138 stdnum EAN validation has no Rust equivalent yet")
}

/// Normalize and validate a UAE TIN (10 digits).
pub fn ae_tin_validate(value: &str) -> ValidatorResult {
    let value = strip_non_digits(value);
    if !regex_fullmatch(&AE_TIN_RE, &value) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    Ok(value)
}

/// Normalize and validate a Dutch KVK number.
pub fn nl_kvk_validate(value: &str) -> ValidatorResult {
    let value = strip_non_digits(value);
    if !regex_fullmatch(&NL_KVK_RE, &value) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    Ok(value)
}

/// Normalize and validate a Dutch OIN.
pub fn nl_oin_validate(value: &str) -> ValidatorResult {
    let value = strip_non_digits(value);
    if !regex_fullmatch(&NL_OIN_RE, &value) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    Ok(value)
}

/// Normalize and validate a Singapore UEN.
///
/// Also accepts the prefixed forms under which the SGNIC SMP registers
/// participants for Peppol scheme 0195. Only the prefixes wrapping a UEN have
/// their remainder validated; the test and universal identifiers are taken as
/// they are.
pub fn sg_uen_validate(value: &str) -> ValidatorResult {
    match stdnum_sg_uen_validate(value) {
        Ok(normalized) => Ok(normalized),
        Err(original_error) => {
            let (prefix, remainder_start) = match value.char_indices().nth(5) {
                Some((idx, _)) => (value[..idx].to_uppercase(), idx),
                // value[:5].upper() on a shorter value keeps the whole string.
                None => (value.to_uppercase(), value.len()),
            };
            let remainder = &value[remainder_start..];
            // SG_PEPPOL_PREFIX_RE.fullmatch(prefix)
            let caps = SG_PEPPOL_PREFIX_RE
                .captures(&prefix)
                .filter(|caps| caps.get(0).map(|m| m.start() == 0 && m.end() == prefix.len()).unwrap_or(false));
            if let Some(caps) = caps {
                if caps.name("uen_prefix").is_some() {
                    return stdnum_sg_uen_validate(remainder).map(|validated| format!("{prefix}{validated}"));
                }
                if caps.name("other_prefix").is_some() && !remainder.is_empty() {
                    return Ok(format!("{prefix}{remainder}"));
                }
            }
            Err(original_error)
        }
    }
}

/// Validate a Thai branch code (exactly 5 digits).
pub fn th_branch_code_validate(value: &str) -> ValidatorResult {
    if !regex_fullmatch(&TH_BRANCH_CODE_RE, value) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    Ok(value.to_string())
}

/// Normalize and validate a Pakistani Consumer Identification (a 13-digit CNIC).
pub fn pk_cn_validate(value: &str) -> ValidatorResult {
    let value = value.replace('-', "").replace(' ', "");
    if !regex_fullmatch(&PK_CN_RE, &value) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    let chars: Vec<char> = value.chars().collect();
    Ok(format!(
        "{}-{}-{}",
        chars[..5].iter().collect::<String>(),
        chars[5..12].iter().collect::<String>(),
        chars[12]
    ))
}

/// Validate an email address (`single_email_re` from `odoo.tools.mail`).
pub fn validate_email(value: &str) -> ValidatorResult {
    if !single_email_re_is_match(value) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    Ok(value.to_string())
}

/// Validate an Italian CUC code (8 alphanumeric characters, upper-cased).
pub fn it_cuc_validate(value: &str) -> ValidatorResult {
    let value = value.trim();
    // `len(value) != 8 or not value.isalnum()`
    if value.chars().count() != 8 || !value.chars().all(char::is_alphanumeric) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    Ok(value.to_uppercase())
}

/// Austrian Firmenbuchnummer. UID values are still accepted because AT_EN used
/// to be deduced from the VAT (and migrated from company_registry with the UID
/// validator). TODO master: drop the UID fallback + upgrade script removing
/// UID-shaped AT_EN values.
pub fn at_en_validate(number: &str) -> ValidatorResult {
    let original_error = match stdnum_at_businessid_validate(&number.to_lowercase()) {
        Ok(validated) => return Ok(validated),
        Err(err) => err,
    };
    if stdnum_at_uid_is_valid(number) {
        // 'ATU12345675' -> 'U12345675', same as before
        return stdnum_at_uid_compact(number);
    }
    Err(original_error)
}

/// Check if the number is a valid Austrian tax identification number.
///
/// This checks the length (9 digits) and the verification digit. We have to
/// use this instead of `stdnum.at.tin.validate` because it tries to import
/// another one (can't open orphan path).
pub fn at_steuernummer_validate(number: &str) -> ValidatorResult {
    let number = stdnum_at_tin_compact(number);
    if !regex_fullmatch(&AT_TIN_RE, &number) {
        return Err(IdentifierValidationError::InvalidFormat);
    }
    let s = stdnum_at_tin_calc_check_digit(&number);
    if s != number.chars().last().map(String::from).unwrap_or_default() {
        return Err(IdentifierValidationError::InvalidChecksum);
    }
    Ok(number)
}

/// Croatian OIB. GLN values are still accepted because HR_EN used to be
/// validated as a GLN. TODO master: drop the fallback + upgrade script
/// removing non-OIB-shaped HR_EN values.
pub fn hr_en_validate(number: &str) -> ValidatorResult {
    match stdnum_hr_oib_validate(number) {
        Ok(validated) => Ok(validated),
        Err(original_error) => stdnum_ean_validate(number).map_err(|_| original_error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ae_tin() {
        assert_eq!(ae_tin_validate("1001234567").unwrap(), "1001234567");
        assert_eq!(ae_tin_validate("100.123-456 7").unwrap(), "1001234567");
        assert_eq!(ae_tin_validate("100123456").unwrap_err(), IdentifierValidationError::InvalidFormat);
        assert_eq!(ae_tin_validate("10012345678").unwrap_err(), IdentifierValidationError::InvalidFormat);
    }

    #[test]
    fn nl_kvk_and_oin() {
        assert_eq!(nl_kvk_validate("12345678").unwrap(), "12345678");
        assert_eq!(nl_kvk_validate("1234 5678").unwrap(), "12345678");
        assert_eq!(nl_kvk_validate("1234567").unwrap_err(), IdentifierValidationError::InvalidFormat);
        assert_eq!(nl_oin_validate("00000003123456780000").unwrap(), "00000003123456780000");
        assert_eq!(nl_oin_validate("000000031234567800").unwrap_err(), IdentifierValidationError::InvalidFormat);
    }

    #[test]
    fn th_branch_code() {
        assert_eq!(th_branch_code_validate("00000").unwrap(), "00000");
        assert_eq!(th_branch_code_validate("1234").unwrap_err(), IdentifierValidationError::InvalidFormat);
        assert_eq!(th_branch_code_validate("123456").unwrap_err(), IdentifierValidationError::InvalidFormat);
    }

    #[test]
    fn pk_cn() {
        assert_eq!(pk_cn_validate("12345-1234567-8").unwrap(), "12345-1234567-8");
        assert_eq!(pk_cn_validate("1234512345678").unwrap(), "12345-1234567-8");
        assert_eq!(pk_cn_validate("12345 1234567 8").unwrap(), "12345-1234567-8");
        assert_eq!(pk_cn_validate("123451234567").unwrap_err(), IdentifierValidationError::InvalidFormat);
    }

    #[test]
    fn email_validation() {
        assert_eq!(validate_email("raoul@grosbedon.fr").unwrap(), "raoul@grosbedon.fr");
        assert_eq!(validate_email("Raoul <raoul@grosbedon.fr>").unwrap_err(), IdentifierValidationError::InvalidFormat);
    }

    #[test]
    fn it_cuc() {
        assert_eq!(it_cuc_validate("A1B2C3D4").unwrap(), "A1B2C3D4");
        assert_eq!(it_cuc_validate(" a1b2c3d4 ").unwrap(), "A1B2C3D4");
        assert_eq!(it_cuc_validate("A1B2C3D").unwrap_err(), IdentifierValidationError::InvalidFormat);
        assert_eq!(it_cuc_validate("A1B2C3D4-").unwrap_err(), IdentifierValidationError::InvalidFormat);
    }
}
