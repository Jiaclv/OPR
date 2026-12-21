//! Port of `odoo/tools/bank_account_number.py` (unit: tools-e).
//!
//! IBAN / CLABE validation and formatting. The `env` parameter of the Python
//! functions is only used for `env._(...)` translations; per the porting guide
//! the messages keep their English text and the parameter is dropped
//! (documented deviation). `ValidationError` maps to `OdooError::validation`.

use once_cell::sync::Lazy;
use regex::Regex;

use odoo::prelude::*;

static NON_WORD_OR_UNDERSCORE_RE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[\W_]").unwrap());

/// Returns the basic bank account number corresponding to an IBAN.
/// Note: the BBAN is not the same as the domestic bank account number!
/// The relation between IBAN, BBAN and domestic can be found here:
/// http://www.ecbs.org/iban.htm
pub fn get_bban_from_iban(iban: &str) -> String {
    normalize_account_number(Some(iban))[4..].to_string()
}

/// Get part of the iban depending on the mask
///
/// ```text
/// # template = 'ITkk KBBB BBSS SSSC CCCC CCCC CCC'
/// # partner.account_number = 'IT60X0542811101000000123456'
/// get_iban_part(partner.account_number, 'bank') == '05428'
/// get_iban_part(partner.account_number, 'account') == '000000123456'
/// ```
///
/// Returns `None` in case of failure (Python returns `False`).
pub fn get_iban_part(iban: &str, number_kind: &str) -> Option<String> {
    let iban_part_map = [
        // General
        ("bank", 'B'),           // Bank national code
        ("branch", 'S'),         // Branch code
        ("account", 'C'),        // Account number
        // Checksums
        ("check", 'k'),          // Check digits
        ("check_national", 'K'), // National check digits
        // Custom special
        ("account_type", 'T'),     // Account type for Bulgaria, Guatemala
        ("balance_account", 'A'),  // Balance Account Number for Belarus
        ("fiscal_code", 'F'),      // Tax Identification Number for Iceland (Kennitala)
        ("reserved", 'R'),         // Zero, reserved for Turkey
    ];
    let mask_char = iban_part_map
        .iter()
        .find(|(kind, _)| *kind == number_kind.to_lowercase())
        .map(|(_, mask)| *mask)?;

    let iban = normalize_account_number(Some(iban));
    let country_code = iban.chars().take(2).collect::<String>().to_lowercase();

    // Removing the country code from both the IBAN and the mask, since it can
    // have some mask chars
    let iban_nocc: Vec<char> = iban.chars().skip(2).collect();
    let template = get_iban_template(&country_code)?;
    let template_nocc: Vec<char> = template.replace(' ', "").chars().skip(2).collect();
    if template_nocc.is_empty() {
        return None;
    }
    let part: String = iban_nocc
        .into_iter()
        .zip(template_nocc)
        .filter(|(_, t)| *t == mask_char)
        .map(|(c, _)| c)
        .collect();
    Some(part)
}

/// Validate an IBAN, returning it normalized. The Python version raises
/// `ValidationError(env._(msg))`; here: `OdooError::validation` with the
/// English message.
pub fn validate_iban(iban: &str) -> OdooResult<String> {
    let iban = normalize_account_number(Some(iban));
    if iban.is_empty() {
        return Err(OdooError::validation("There is no IBAN code."));
    }

    let country_code = iban.chars().take(2).collect::<String>().to_lowercase();
    let iban_template = match get_iban_template(&country_code) {
        Some(template) => template,
        None => {
            return Err(OdooError::validation(
                "The IBAN is invalid, it should begin with the country code",
            ))
        }
    };
    if iban.chars().count() != iban_template.replace(' ', "").chars().count()
        || !iban.chars().all(|c| c.is_ascii_alphanumeric())
    {
        return Err(OdooError::validation(format!(
            "The IBAN does not seem to be correct. You should have entered something like this {}\nWhere B = National bank code, S = Branch code, C = Account No, k = Check digit",
            iban_template
        )));
    }

    // check_chars = iban[4:] + iban[:4], each char converted from base 36
    // (0..9, A..Z -> 0..35) into its decimal digits, then the whole digit
    // string must be congruent to 1 modulo 97. The Python code builds one big
    // integer; here the modulo is accumulated digit by digit, which is
    // mathematically identical.
    let check_chars: Vec<char> = iban.chars().skip(4).chain(iban.chars().take(4)).collect();
    let mut remainder: u64 = 0;
    for c in check_chars {
        let value = c.to_digit(36)
            .ok_or_else(|| OdooError::validation("This IBAN does not pass the validation check, please verify it."))?;
        for digit in value.to_string().chars() {
            remainder = (remainder * 10 + digit.to_digit(10).unwrap() as u64) % 97;
        }
    }
    if remainder != 1 {
        return Err(OdooError::validation(
            "This IBAN does not pass the validation check, please verify it.",
        ));
    }

    Ok(iban)
}

/// Validate a Mexican CLABE, returning it normalized. The Python version
/// raises `ValidationError(env._(msg))`; here: `OdooError::validation`.
pub fn validate_clabe(clabe: &str) -> OdooResult<String> {
    let clabe = normalize_account_number(Some(clabe));

    // `not isinstance(clabe, str) or len(clabe) != 18 or not clabe.isdigit()`
    // — normalize_account_number always returns a String, so only the length
    // and digit checks remain.
    if clabe.chars().count() != 18 || !clabe.chars().all(|c| c.is_ascii_digit()) {
        return Err(OdooError::validation("CLABE should be a string of 18 digits."));
    }

    let factors = [3, 7, 1];
    let mut total = 0;
    let digits: Vec<u32> = clabe.chars().take(17).map(|c| c.to_digit(10).unwrap()).collect();
    for (i, digit) in digits.iter().enumerate() {
        let factor = factors[i % 3];
        total += (digit * factor) % 10;
    }

    let expected = (10 - (total % 10)) % 10;
    let actual = clabe.chars().nth(17).unwrap().to_digit(10).unwrap(); // checksum

    if expected != actual {
        return Err(OdooError::validation(
            "This CLABE does not pass the checksum check, please verify it.",
        ));
    }

    Ok(clabe)
}

/// Normalize an account number: strip everything that is not a word character
/// (nor `_`), upper-case. `None` is treated like Python's falsy input.
pub fn normalize_account_number(account_number: Option<&str>) -> String {
    NON_WORD_OR_UNDERSCORE_RE
        .replace_all(account_number.unwrap_or(""), "")
        .to_uppercase()
}

/// Format an account number for display: IBANs in groups of 4, CLABEs as
/// `XXX XXX XXXXXXXXXXX X`; other numbers are returned unchanged.
pub fn format_account_number(account_number: &str) -> String {
    let format_iban = |iban: &str| -> String {
        let chars: Vec<char> = iban.chars().collect();
        chars
            .chunks(4)
            .map(|chunk| chunk.iter().collect::<String>())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let format_clabe = |clabe: &str| -> String {
        let chars: Vec<char> = clabe.chars().collect();
        format!(
            "{} {} {} {}",
            chars[..3].iter().collect::<String>(),
            chars[3..6].iter().collect::<String>(),
            chars[6..17].iter().collect::<String>(),
            chars[17]
        )
    };

    let account_number = account_number.to_string();
    for validator_formatter in [
        (
            validate_iban as fn(&str) -> OdooResult<String>,
            format_iban as fn(&str) -> String,
        ),
        (
            validate_clabe as fn(&str) -> OdooResult<String>,
            format_clabe as fn(&str) -> String,
        ),
    ] {
        let (validator, formatter) = validator_formatter;
        match validator(&account_number) {
            Ok(validated) => return formatter(&validated),
            // `except ValidationError: pass` — both validators only raise
            // `OdooError::ValidationError`.
            Err(_) => {}
        }
    }
    account_number
}

/// Map ISO 3166-1 -> IBAN template, as described here:
/// http://en.wikipedia.org/wiki/International_Bank_Account_Number#IBAN_formats_by_country
static IBAN_TEMPLATES: &[(&str, &str)] = &[
    ("ad", "ADkk BBBB SSSS CCCC CCCC CCCC"), // Andorra
    ("ae", "AEkk BBBC CCCC CCCC CCCC CCC"),  // United Arab Emirates
    ("al", "ALkk BBBS SSSK CCCC CCCC CCCC CCCC"), // Albania
    ("at", "ATkk BBBB BCCC CCCC CCCC"),      // Austria
    ("az", "AZkk BBBB CCCC CCCC CCCC CCCC CCCC"), // Azerbaijan
    ("ba", "BAkk BBBS SSCC CCCC CCKK"),      // Bosnia and Herzegovina
    ("be", "BEkk BBBC CCCC CCKK"),           // Belgium
    ("bg", "BGkk BBBB SSSS TTCC CCCC CC"),   // Bulgaria
    ("bh", "BHkk BBBB CCCC CCCC CCCC CC"),   // Bahrain
    ("br", "BRkk BBBB BBBB SSSS SCCC CCCC CCCT N"), // Brazil
    ("by", "BYkk BBBB AAAA CCCC CCCC CCCC CCCC"), // Belarus
    ("ch", "CHkk BBBB BCCC CCCC CCCC C"),    // Switzerland
    ("cr", "CRkk BBBC CCCC CCCC CCCC CC"),   // Costa Rica
    ("cy", "CYkk BBBS SSSS CCCC CCCC CCCC CCCC"), // Cyprus
    ("cz", "CZkk BBBB SSSS SSCC CCCC CCCC"), // Czech Republic
    ("de", "DEkk BBBB BBBB CCCC CCCC CC"),   // Germany
    ("dk", "DKkk BBBB CCCC CCCC CC"),        // Denmark
    ("do", "DOkk BBBB CCCC CCCC CCCC CCCC CCCC"), // Dominican Republic
    ("ee", "EEkk BBSS CCCC CCCC CCCK"),      // Estonia
    ("es", "ESkk BBBB SSSS KKCC CCCC CCCC"), // Spain
    ("fi", "FIkk BBBB BBCC CCCC CK"),        // Finland
    ("fo", "FOkk CCCC CCCC CCCC CC"),        // Faroe Islands
    ("fr", "FRkk BBBB BSSS SSCC CCCC CCCC CKK"), // France
    ("gb", "GBkk BBBB SSSS SSCC CCCC CC"),   // United Kingdom
    ("ge", "GEkk BBCC CCCC CCCC CCCC CC"),   // Georgia
    ("gi", "GIkk BBBB CCCC CCCC CCCC CCC"),  // Gibraltar
    ("gl", "GLkk BBBB CCCC CCCC CC"),        // Greenland
    ("gr", "GRkk BBBS SSSC CCCC CCCC CCCC CCC"), // Greece
    ("gt", "GTkk BBBB MMTT CCCC CCCC CCCC CCCC"), // Guatemala
    ("hr", "HRkk BBBB BBBC CCCC CCCC C"),    // Croatia
    ("hu", "HUkk BBBS SSSC CCCC CCCC CCCC CCCC"), // Hungary
    ("ie", "IEkk BBBB SSSS SSCC CCCC CC"),   // Ireland
    ("il", "ILkk BBBS SSCC CCCC CCCC CCC"),  // Israel
    ("is", "FSkk BBBB SSCC CCCC FFFF FFFF FF"), // Iceland
    ("it", "ITkk KBBB BBSS SSSC CCCC CCCC CCC"), // Italy
    ("jo", "JOkk BBBB SSSS CCCC CCCC CCCC CCCC CC"), // Jordan
    ("kw", "KWkk BBBB CCCC CCCC CCCC CCCC CCCC CC"), // Kuwait
    ("kz", "KZkk BBBC CCCC CCCC CCCC"),      // Kazakhstan
    ("lb", "LBkk BBBB CCCC CCCC CCCC CCCC CCCC"), // Lebanon
    ("li", "LIkk BBBB BCCC CCCC CCCC C"),    // Liechtenstein
    ("lt", "LTkk BBBB BCCC CCCC CCCC"),      // Lithuania
    ("lu", "LUkk BBBC CCCC CCCC CCCC"),      // Luxembourg
    ("lv", "LVkk BBBB CCCC CCCC CCCC C"),    // Latvia
    ("mc", "MCkk BBBB BSSS SSCC CCCC CCCC CKK"), // Monaco
    ("md", "MDkk BBCC CCCC CCCC CCCC CCCC"), // Moldova
    ("me", "MEkk BBBC CCCC CCCC CCCC KK"),   // Montenegro
    ("mk", "MKkk BBBC CCCC CCCC CKK"),       // Macedonia
    ("mr", "MRkk BBBB BSSS SSCC CCCC CCCC CKK"), // Mauritania
    ("mt", "MTkk BBBB SSSS SCCC CCCC CCCC CCCC CCC"), // Malta
    ("mu", "MUkk BBBB BBSS CCCC CCCC CCCC CCCC CC"), // Mauritius
    ("nl", "NLkk BBBB CCCC CCCC CC"),        // Netherlands
    ("no", "NOkk BBBB CCCC CCK"),            // Norway
    ("om", "OMkk BBBC CCCC CCCC CCCC CCC"),  // Oman
    ("pk", "PKkk BBBB CCCC CCCC CCCC CCCC"), // Pakistan
    ("pl", "PLkk BBBS SSSK CCCC CCCC CCCC CCCC"), // Poland
    // Palestinian territories: Wikipedia has no 'X's, just uses 'C', Harvard
    // reference does the same.
    ("ps", "PSkk BBBB CCCC CCCC CCCC CCCC CCCC C"), // Palestinian
    ("pt", "PTkk BBBB SSSS CCCC CCCC CCCK K"), // Portugal
    ("qa", "QAkk BBBB CCCC CCCC CCCC CCCC CCCC C"), // Qatar
    ("ro", "ROkk BBBB CCCC CCCC CCCC CCCC"), // Romania
    ("rs", "RSkk BBBC CCCC CCCC CCCC KK"),   // Serbia
    ("sa", "SAkk BBCC CCCC CCCC CCCC CCCC"), // Saudi Arabia
    ("se", "SEkk BBBB CCCC CCCC CCCC CCCC"), // Sweden
    ("si", "SIkk BBSS SCCC CCCC CKK"),       // Slovenia
    ("sk", "SKkk BBBB SSSS SSCC CCCC CCCC"), // Slovakia
    ("sm", "SMkk KBBB BBSS SSSC CCCC CCCC CCC"), // San Marino
    ("tn", "TNkk BBSS SCCC CCCC CCCC CCCC"), // Tunisia
    ("tr", "TRkk BBBB BRCC CCCC CCCC CCCC CC"), // Turkey
    ("ua", "UAkk BBBB BBCC CCCC CCCC CCCC CCCC C"), // Ukraine
    ("vg", "VGkk BBBB CCCC CCCC CCCC CCCC"), // Virgin Islands
    ("xk", "XKkk BBBB CCCC CCCC CCCC"),      // Kosovo
];

fn get_iban_template(country_code: &str) -> Option<&'static str> {
    IBAN_TEMPLATES
        .iter()
        .find(|(code, _)| *code == country_code)
        .map(|(_, template)| *template)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_normalize_account_number() {
        assert_eq!(normalize_account_number(Some(" BE68 5390-0754_7034 ")), "BE68539007547034");
        assert_eq!(normalize_account_number(Some("bel-78")), "BEL78");
        assert_eq!(normalize_account_number(None), "");
        assert_eq!(normalize_account_number(Some("")), "");
    }

    #[test]
    fn test_validate_iban_valid() {
        assert_eq!(validate_iban("BE68539007547034").unwrap(), "BE68539007547034");
        assert_eq!(validate_iban("gb82 west 1234 5698 7654 32").unwrap(), "GB82WEST12345698765432");
        assert_eq!(validate_iban("DE89370400440532013000").unwrap(), "DE89370400440532013000");
        assert_eq!(validate_iban("IT60X0542811101000000123456").unwrap(), "IT60X0542811101000000123456");
    }

    #[test]
    fn test_validate_iban_invalid() {
        // empty
        assert!(validate_iban("").is_err());
        // unknown country code
        assert!(validate_iban("ZZ123").is_err());
        // wrong length
        assert!(validate_iban("BE6853900754703").is_err());
        // bad checksum
        assert!(validate_iban("BE68539007547035").is_err());
    }

    #[test]
    fn test_get_bban_from_iban() {
        assert_eq!(get_bban_from_iban("BE68539007547034"), "539007547034");
        // Python: normalize('bel-78') == 'BEL78', [4:] == '8'
        assert_eq!(get_bban_from_iban("bel-78"), "8");
    }

    #[test]
    fn test_get_iban_part() {
        let iban = "IT60X0542811101000000123456";
        assert_eq!(get_iban_part(iban, "bank").unwrap(), "05428");
        assert_eq!(get_iban_part(iban, "account").unwrap(), "000000123456");
        assert_eq!(get_iban_part(iban, "check").unwrap(), "60");
        assert_eq!(get_iban_part(iban, "check_national").unwrap(), "X");
        assert_eq!(get_iban_part(iban, "branch").unwrap(), "11101");
        // unknown kind -> False
        assert_eq!(get_iban_part(iban, "unknown_kind"), None);
        // unknown country -> False
        assert_eq!(get_iban_part("ZZ60X0542811101000000123456", "bank"), None);
    }

    #[test]
    fn test_validate_clabe() {
        // 00201000000000000 + check digit (3*0+7*0+1*2+3*0+7*1 = 9 -> 10-9 = 1)
        assert_eq!(validate_clabe("002010000000000001").unwrap(), "002010000000000001");
        assert_eq!(validate_clabe("0020-1000-0000-0000-01").unwrap(), "002010000000000001");
        // bad checksum
        assert!(validate_clabe("002010000000000002").is_err());
        // wrong length
        assert!(validate_clabe("0020100000000000").is_err());
        // not only digits
        assert!(validate_clabe("0020100000000000ab").is_err());
    }

    #[test]
    fn test_format_account_number() {
        assert_eq!(format_account_number("BE68539007547034"), "BE68 5390 0754 7034");
        assert_eq!(format_account_number("002010000000000001"), "002 010 00000000000 1");
        // falls back to the raw number, unchanged (the Python loop only
        // reassigns `account_number` on a successful validation)
        assert_eq!(format_account_number("bel-78"), "bel-78");
    }
}
