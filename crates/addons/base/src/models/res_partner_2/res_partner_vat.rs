//! Port of `odoo/addons/base/models/res_partner.py` lines 1937-2479 -- the
//! per-country VAT check/format helpers of `ResPartner`
//! (`_convert_hu_local_to_eu_vat`, `_ie_check_char`, the `check_vat_*`,
//! `format_vat_*` methods and `is_valid_ruc_ec`).
//! (unit base-res-partner-2)
//!
//! Several of these methods delegate to `python-stdnum`, which has no Rust
//! equivalent yet; those call sites are `todo!()`s (the pure logic around
//! them -- regexes, checksums, formatting -- is fully ported and tested).
//! The class-level regex attributes of the Python file become the
//! module-level `LazyLock<Regex>` statics below.

use std::sync::LazyLock;

use chrono::NaiveDate;
use odoo::prelude::*;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use regex::Regex;

use super::res_partner::{PK_VAT, util_clean};

// -------------------------------------------------------------------------
// Class-level regex attributes (res_partner.py)
// -------------------------------------------------------------------------

/// `_check_vat_al_re` (res_partner.py:1955).
static CHECK_VAT_AL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[JKLM][0-9]{8}[A-Z]$").unwrap());

/// `__check_vat_br_re` (res_partner.py:1964) -- minimal regex matching similar
/// to stdnum. Derived from
/// https://github.com/arthurdejong/python-stdnum/commit/d3ec3bd7fefe0d0a708b6594a66de28777eb9b8d
/// Used by [`is_cnpj_valid`]; `check_vat_br` cannot reach it before the stdnum
/// `is_valid` call is ported (see the `todo!` there).
#[allow(dead_code)]
static CHECK_VAT_BR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\dA-Z]+$").unwrap());

/// `_check_vat_ch_re` (res_partner.py:1984); Python uses `.match()`, the
/// pattern is anchored at the start here.
static CHECK_VAT_CH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^E([0-9]{9}|-[0-9]{3}\.[0-9]{3}\.[0-9]{3})( )?(MWST|TVA|IVA)$").unwrap()
});

/// `_check_vat_cr_re` (res_partner.py:2013).
static CHECK_VAT_CR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[1-9]\d{8}|\d{10}|[1-9]\d{10,11})$").unwrap());

/// `__check_vat_gt_testing_infile` (res_partner.py:2047) -- our EDI provider
/// Infile has designated this range of testing VATs for our customers.
static CHECK_VAT_GT_TESTING_INFILE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^98[0-9]{10}K").unwrap());

/// `_check_tin_hu_individual_re` (res_partner.py:2058).
static CHECK_TIN_HU_INDIVIDUAL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^8\d{9}$").unwrap());

/// `_check_tin_hu_companies_re` (res_partner.py:2059).
static CHECK_TIN_HU_COMPANIES_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{8}-?[1-5]-?\d{2}$").unwrap());

/// `_check_tin_hu_european_re` (res_partner.py:2060).
static CHECK_TIN_HU_EUROPEAN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{8}$").unwrap());

/// `_check_vat_mx_re` (res_partner.py:2137) -- Mexican VAT verification,
/// contributed by Vauxoo and Panos Christeas <p_christ@hol.gr>. Python uses
/// `.fullmatch()`, the pattern is anchored at both ends here.
static CHECK_VAT_MX_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<primeras>[A-Za-z\x{00D1}\x{00F1}&]{3,4})[ \-_]?(?P<ano>[0-9]{2})(?P<mes>[01][0-9])(?P<dia>[0-3][0-9])[ \-_]?(?P<code>[A-Za-z0-9&\x{00D1}\x{00F1}]{3})$",
    )
    .unwrap()
});

/// `_check_vat_ph_re` (res_partner.py:2206) -- Philippines TIN (+ branch code)
/// validation; Python uses `.match()`, the pattern is anchored here.
static CHECK_VAT_PH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{3}-\d{3}-\d{3}(-\d{3,5})?$").unwrap());

/// `_check_tin1_ro_natural_persons` (res_partner.py:2216); Python uses
/// `.match()`, the pattern is anchored here.
static CHECK_TIN1_RO_NATURAL_PERSONS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[1-9]\d{2}(0[1-9]|1[0-2])(0[1-9]|[12]\d|3[01])\d{6}").unwrap());

/// `_check_tin2_ro_natural_persons` (res_partner.py:2217).
static CHECK_TIN2_RO_NATURAL_PERSONS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^9000\d{9}").unwrap());

/// `_check_vat_sa_re` (res_partner.py:2250).
static CHECK_VAT_SA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^3[0-9]{13}3$").unwrap());

/// `__check_vat_vn_re` (res_partner.py:2378).
static CHECK_VAT_VN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{10}(?:-?\d{3})?$|^\d{12}$").unwrap());

/// `__check_vat_vn_companies_re` (res_partner.py:2379).
static CHECK_VAT_VN_COMPANIES_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{10}(?:-?\d{3})?$").unwrap());

/// The GSTIN formats of `check_vat_in` (res_partner.py:2116): Normal,
/// Composite, Casual GSTIN; UN/ON Body GSTIN; Revised NRI GSTIN; NRI GSTIN;
/// TDS GSTIN; TCS GSTIN. Python uses `.match()` per pattern, each is
/// anchored here.
static ALL_GSTIN_RES: [LazyLock<Regex>; 6] = [
    LazyLock::new(|| {
        Regex::new(r"^[0-9]{2}[A-Z]{5}[0-9]{4}[A-Z]{1}[1-9A-Z]{1}[Z1-9A-J]{1}[0-9A-Z]{1}").unwrap()
    }),
    LazyLock::new(|| Regex::new(r"^[0-9]{4}[A-Z]{3}[0-9]{5}[UO]{1}[N][A-Z0-9]{1}").unwrap()),
    LazyLock::new(|| Regex::new(r"^[0-9]{4}[A-Z]{3}[0-9]{5}[A-Z]{3}").unwrap()),
    LazyLock::new(|| Regex::new(r"^[0-9]{4}[A-Z]{3}[0-9]{5}[N][R][0-9A-Z]{1}").unwrap()),
    LazyLock::new(|| {
        Regex::new(r"^[0-9]{2}[A-Z]{4}[A-Z0-9]{1}[0-9]{4}[A-Z]{1}[1-9A-Z]{1}[DK]{1}[0-9A-Z]{1}")
            .unwrap()
    }),
    LazyLock::new(|| Regex::new(r"^[0-9]{2}[A-Z]{5}[0-9]{4}[A-Z]{1}[1-9A-Z]{1}[C]{1}[0-9A-Z]{1}").unwrap()),
];

// -------------------------------------------------------------------------
// Private helpers
// -------------------------------------------------------------------------

/// `is_cnpj_valid` (res_partner.py:1967, nested in `check_vat_br`).
/// Reachable once the stdnum CPF call in `check_vat_br` is ported; exercised
/// by the tests below.
#[allow(dead_code)]
fn is_cnpj_valid(vat: &str) -> bool {
    let vat = util_clean(vat, " -./").to_uppercase();
    if vat.starts_with("000000000000") || vat.chars().count() != 14 {
        return false;
    }
    if CHECK_VAT_BR_RE.is_match(&vat) {
        let mut values: Vec<i64> = vat.chars().take(12).map(|n| n as i64 - 48).collect();
        let weights = [5i64, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
        // Python: d1 = (11 - sum(w * v ...)) % 11 % 10 -- the modulo of a
        // possibly negative number uses Python's semantics (rem_euclid).
        let d1 = (11 - values.iter().zip(weights).map(|(v, w)| w * v).sum::<i64>()).rem_euclid(11) % 10;
        values.push(d1);
        let weights = [6i64, 5, 4, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
        let d2 = (11 - values.iter().zip(weights).map(|(v, w)| w * v).sum::<i64>()).rem_euclid(11) % 10;
        let last_two: String = vat.chars().skip(12).collect();
        return last_two == format!("{d1}{d2}");
    }
    false
}

/// `luhn.validate` (python-stdnum `stdnum.luhn`) -- no Rust equivalent yet.
/// This is the exact call the `todo!` in `check_vat_id` stands for.
#[allow(dead_code)]
fn luhn_validate(_number: &str) -> Result<(), std::num::ParseIntError> {
    todo!("TODO(port): res_partner.py:2099 uses stdnum.luhn.validate (third-party library python-stdnum)")
}

/// `calc_check_digit` (res_partner.py:2307, nested in `check_vat_uy`):
/// calculate the check digit.
fn calc_check_digit(number: &str) -> String {
    let weights = [4i64, 3, 2, 9, 8, 7, 6, 5, 4, 3, 2];
    let total: i64 = weights
        .iter()
        .zip(number.chars())
        .map(|(w, n)| w * (n as i64 - 48))
        .sum();
    // Python: str(-total % 11) -- the modulo of a negative number.
    (-(total % 11)).rem_euclid(11).to_string()
}

/// `_ie_check_char(self, vat)` (res_partner.py:1943): the check character of
/// an Irish VAT number; `Value::Int(-1)` where Python returns `-1`.
fn ie_check_char(vat: &str) -> Value {
    // vat = vat.zfill(8)
    let mut chars: Vec<char> = vat.chars().collect();
    while chars.len() < 8 {
        chars.insert(0, '0');
    }
    let mut extra = 0i64;
    let seventh = chars[7];
    if !" W".contains(seventh) {
        if seventh.is_alphabetic() {
            extra = 9 * (seventh as i64 - 64);
        } else {
            // invalid
            return Value::Int(-1);
        }
    }
    let checksum: i64 = extra
        + (0i64..7)
            .map(|i| (8 - i) * chars[i as usize].to_digit(10).map(|d| d as i64).unwrap_or(0))
            .sum::<i64>();
    "WABCDEFGHIJKLMNOPQRSTUV"
        .chars()
        .nth(checksum.rem_euclid(23) as usize)
        .map(|c| Value::from(c.to_string()))
        .unwrap_or(Value::Int(-1))
}

/// The body of `check_vat_vn` before the format helper (res_partner.py:2378).
fn check_vat_vn_regex(vat: &str) -> bool {
    CHECK_VAT_VN_RE.is_match(vat.trim())
}

// -------------------------------------------------------------------------
// The methods, in the order of the Python file
// -------------------------------------------------------------------------

method! {
    /// `_convert_hu_local_to_eu_vat(self, local_vat)` (res_partner.py:1938).
    async fn _convert_hu_local_to_eu_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let local_vat: String = p.get("local_vat", String::new())?;
        p.done()?;
        let _ = recs;
        if CHECK_TIN_HU_COMPANIES_RE.is_match(&local_vat) || CHECK_TIN_HU_EUROPEAN_RE.is_match(&local_vat) {
            let prefix: String = local_vat.chars().take(8).collect();
            Ok(Ret::Value(Value::from(format!("HU{prefix}"))))
        } else {
            Ok(Ret::Value(Value::Bool(false)))
        }
    }
}

method! {
    /// `_ie_check_char(self, vat)` (res_partner.py:1943).
    async fn _ie_check_char(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(ie_check_char(&vat)))
    }
}

method! {
    /// `check_vat_al(self, vat)` (res_partner.py:1957): check Albania VAT
    /// number.
    async fn check_vat_al(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // split_vat(vat, default_country_code='al') -- the stdnum
        // normalization step of odoo_tools::business_data::split_vat is still
        // a todo!() there (country code 'AL' is not in its exclusion list).
        let (_prefix, number) = odoo_tools::business_data::split_vat(&vat, "al");
        Ok(Ret::Value(Value::from(
            number.chars().count() == 10 && CHECK_VAT_AL_RE.is_match(&number),
        )))
    }
}

method! {
    /// `check_vat_br(self, vat)` (res_partner.py:1966).
    async fn check_vat_br(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // is_cpf_valid = stdnum.get_cc_module('br', 'cpf').is_valid
        todo!(
            "TODO(port): res_partner.py:1981 uses stdnum.get_cc_module('br', 'cpf').is_valid \
             (third-party library python-stdnum); the CNPJ half is ported as `is_cnpj_valid`"
        )
    }
}

method! {
    /// `check_vat_ch(self, vat)` (res_partner.py:1986): check Switzerland VAT
    /// number.
    ///
    /// A new VAT number format in Switzerland has been introduced between
    /// 2011 and 2013
    /// https://www.estv.admin.ch/estv/fr/home/mehrwertsteuer/fachinformationen/steuerpflicht/unternehmens-identifikationsnummer--uid-.html
    /// The old format "TVA 123456" is not valid since 2014. Accepted formats
    /// are (spaces are ignored):
    ///     CHE#########MWST
    ///     CHE#########TVA
    ///     CHE#########IVA
    ///     CHE-###.###.### MWST
    ///     CHE-###.###.### TVA
    ///     CHE-###.###.### IVA
    ///
    /// /!\ The english abbreviation VAT is not valid /!\
    async fn check_vat_ch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let Some(m) = CHECK_VAT_CH_RE.captures(&vat) else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        // For new TVA numbers, the last digit is a MOD11 checksum digit build
        // with weighting pattern: 5,4,3,2,7,6,5,4
        let group = m.get(1).map(|g| g.as_str()).unwrap_or_default();
        // num = [s for s in match.group(1) if s.isdigit()] -- the digits only
        let num: Vec<i64> = group
            .chars()
            .filter(|c| c.is_ascii_digit())
            .map(|c| c as i64 - '0' as i64)
            .collect();
        if num.len() < 9 {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let factor = [5i64, 4, 3, 2, 7, 6, 5, 4];
        let csum: i64 = (0..8).map(|i| num[i] * factor[i]).sum();
        let check = (11 - (csum % 11)) % 11;
        Ok(Ret::Value(Value::from(check == num[8])))
    }
}

method! {
    /// `check_vat_cr(self, vat)` (res_partner.py:2015):
    /// CÉDULA FÍSICA: 9 digits; CÉDULA JURÍDICA: 10 digits; CÉDULA DIMEX:
    /// 11 or 12 digits; CÉDULA NITE: 10 digits.
    async fn check_vat_cr(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(CHECK_VAT_CR_RE.is_match(&vat))))
    }
}

method! {
    /// `check_vat_de(self, vat)` (res_partner.py:2023).
    async fn check_vat_de(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): res_partner.py:2024 uses stdnum.util.get_cc_module('de', 'vat'/'stnr').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_do(self, vat)` (res_partner.py:2028).
    async fn check_vat_do(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): res_partner.py:2029 uses stdnum.util.get_cc_module('do', 'vat'/'cedula').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_ec(self, vat)` (res_partner.py:2033).
    async fn check_vat_ec(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let vat = util_clean(&vat, " -.").to_uppercase();
        // return self.is_valid_ruc_ec(vat)
        let result = recs.call("is_valid_ruc_ec", &[Value::from(vat.as_str())], &Object::new()).await?;
        Ok(match result {
            odoo_orm::method::Ret::Value(value) => Ret::Value(Value::from(value.is_truthy())),
            odoo_orm::method::Ret::None => Ret::Value(Value::Bool(false)),
            _ => Ret::Value(Value::Bool(false)),
        })
    }
}

method! {
    /// `check_vat_gr(self, vat)` (res_partner.py:2037): allows some custom
    /// test VAT number to be valid to allow testing Greece EDI.
    async fn check_vat_gr(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // vat = gr_vat.compact(vat) -- stdnum's compact strips ' -.'
        let vat = util_clean(&vat, " -.");
        let greece_test_vats = ["047747270", "047747210", "047747220", "117747270", "127747270"];
        if greece_test_vats.contains(&vat.as_str()) {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        todo!(
            "TODO(port): res_partner.py:2044 uses stdnum.util.get_cc_module('gr', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_gt(self, vat)` (res_partner.py:2049): allow some custom
    /// Guatemala NIT numbers to pass the test to be used for testing the
    /// Guatemalan EDI.
    async fn check_vat_gt(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let guatemalan_test_vats = ["11201220K", "11201350K"];
        if guatemalan_test_vats.contains(&vat.as_str()) || CHECK_VAT_GT_TESTING_INFILE_RE.is_match(&vat) {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        todo!(
            "TODO(port): res_partner.py:2056 uses stdnum.util.get_cc_module('gt', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_hu(self, vat)` (res_partner.py:2062): check Hungary VAT
    /// number that can be for example 'HU12345676 or 'xxxxxxxx-y-zz' or
    /// '8xxxxxxxxy'.
    ///
    /// - For xxxxxxxx-y-zz, 'x' can be any number, 'y' is a number between 1
    ///   and 5 depending on the person and the 'zz' is used for region code.
    /// - 8xxxxxxxxy, Tin number for individual, it has to start with an 8 and
    ///   finish with the check digit
    /// - In case of EU format it will be the first 8 digits of the full VAT
    async fn check_vat_hu(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        if CHECK_TIN_HU_COMPANIES_RE.is_match(&vat) || CHECK_TIN_HU_INDIVIDUAL_RE.is_match(&vat)
            || CHECK_TIN_HU_EUROPEAN_RE.is_match(&vat)
        {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        todo!(
            "TODO(port): res_partner.py:2081 uses stdnum.util.get_cc_module('hu', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_id(self, vat)` (res_partner.py:2083): temporary Indonesian
    /// VAT validation to support the new format introduced in January 2024.
    async fn check_vat_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let vat = util_clean(&vat, " -.");
        let len = vat.chars().count();
        if !matches!(len, 15 | 16) || !vat.chars().all(|c| c.is_ascii_digit()) {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        // VAT could be 15 (old numbers) or 16 digits. If there are 15 digits
        // long, the 10th digit is a luhn checksum. In some cases, the 15
        // digits can be transformed in a 16-digit by adding a 0 in front. In
        // such case, we can verify the luhn checksum like for the 15 digits by
        // removing the 0. However, for newly created VAT 16-digits VAT number,
        // there is no checksum.
        if len == 16 && !vat.starts_with('0') {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        let luhn_input: String = if len == 15 {
            vat.chars().take(9).collect()
        } else {
            vat.chars().skip(1).take(9).collect()
        };
        let _ = luhn_input;
        todo!(
            "TODO(port): res_partner.py:2099 uses stdnum.luhn.validate \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_ie(self, vat)` (res_partner.py:2106). TODO: remove in master.
    async fn check_vat_ie(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): res_partner.py:2107 uses stdnum.util.get_cc_module('ie', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_il(self, vat)` (res_partner.py:2109).
    async fn check_vat_il(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): res_partner.py:2110 uses stdnum.util.get_cc_module('il', 'idnr').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_in(self, vat)` (res_partner.py:2113): reference from
    /// https://www.gstzen.in/a/format-of-a-gst-number-gstin.html
    async fn check_vat_in(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        if !vat.is_empty() && vat.chars().count() == 15 {
            return Ok(Ret::Value(Value::from(ALL_GSTIN_RES.iter().any(|re| re.is_match(&vat)))));
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `check_vat_jp(self, vat)` (res_partner.py:2127).
    async fn check_vat_jp(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        if !vat.is_empty() && vat.starts_with('T') {
            vat = vat[1..].to_string();
        }
        let _ = vat;
        todo!(
            "TODO(port): res_partner.py:2130 uses stdnum.util.get_cc_module('jp', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_ma(self, vat)` (res_partner.py:2132).
    async fn check_vat_ma(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(
            !vat.is_empty() && vat.chars().all(|c| c.is_ascii_digit()) && vat.chars().count() == 8,
        )))
    }
}

method! {
    /// `check_vat_mx(self, vat)` (res_partner.py:2143): Mexican VAT
    /// verification -- Verificar RFC México.
    async fn check_vat_mx(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let Some(m) = CHECK_VAT_MX_RE.captures(&vat) else {
            // No valid format
            return Ok(Ret::Value(Value::Bool(false)));
        };
        let mut ano: i32 = m["ano"].parse().unwrap_or(0);
        if ano > 30 {
            ano = 1900 + ano;
        } else {
            ano = 2000 + ano;
        }
        let mes: u32 = m["mes"].parse().unwrap_or(0);
        let dia: u32 = m["dia"].parse().unwrap_or(0);
        // Valid format and valid date
        Ok(Ret::Value(Value::from(NaiveDate::from_ymd_opt(ano, mes, dia).is_some())))
    }
}

method! {
    /// `check_vat_no(self, vat)` (res_partner.py:2167): check Norway VAT
    /// number. See http://www.brreg.no/english/coordination/number.html.
    /// Norway VAT validation, contributed by Rolv Råen (adEgo) <rora@adego.no>;
    /// support for MVA suffix contributed by Bringsvor Consulting AS
    /// (bringsvor@bringsvor.com).
    async fn check_vat_no(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let mut vat = vat;
        if vat.chars().count() == 12 && vat.to_uppercase().ends_with("MVA") {
            vat = vat.chars().take(vat.chars().count() - 3).collect(); // Strictly speaking we should enforce the suffix MVA but...
        }
        if vat.chars().count() != 9 {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let digits: Option<Vec<i64>> =
            vat.chars().map(|c| c.to_digit(10).map(|d| d as i64)).collect();
        let Some(digits) = digits else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        let sum = (3 * digits[0])
            + (2 * digits[1])
            + (7 * digits[2])
            + (6 * digits[3])
            + (5 * digits[4])
            + (4 * digits[5])
            + (3 * digits[6])
            + (2 * digits[7]);
        let mut check = 11 - (sum % 11);
        if check == 11 {
            check = 0;
        }
        if check == 10 {
            // 10 is not a valid check digit for an organization number
            return Ok(Ret::Value(Value::Bool(false)));
        }
        Ok(Ret::Value(Value::from(check == digits[8])))
    }
}

method! {
    /// `check_vat_pe(self, vat)` (res_partner.py:2195): Peruvian VAT
    /// validation, contributed by Vauxoo.
    async fn check_vat_pe(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        if vat.chars().count() != 11 || !vat.chars().all(|c| c.is_ascii_digit()) {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let weights = [5i64, 4, 3, 2, 7, 6, 5, 4, 3, 2];
        let digits: Vec<i64> = vat.chars().map(|c| c.to_digit(10).map(|d| d as i64).unwrap_or(0)).collect();
        let mut dig_check = 11 - ((0..10).map(|f| weights[f] * digits[f]).sum::<i64>() % 11);
        if dig_check == 10 {
            dig_check = 0;
        } else if dig_check == 11 {
            dig_check = 1;
        }
        Ok(Ret::Value(Value::from(digits[10] == dig_check)))
    }
}

method! {
    /// `check_vat_ph(self, vat)` (res_partner.py:2208): Philippines TIN
    /// (+ branch code) validation.
    async fn check_vat_ph(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let len = vat.chars().count();
        Ok(Ret::Value(Value::from(
            (11..=17).contains(&len) && CHECK_VAT_PH_RE.is_match(&vat),
        )))
    }
}

method! {
    /// `check_vat_pk(self, vat)` (res_partner.py:2211): NTN (7 or 8
    /// alphanumeric characters) or CNIC (13 digits): 1234567, B594380,
    /// 1234567-8, 12345-1234567-8.
    async fn check_vat_pk(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        if vat.is_empty() {
            return Ok(Ret::Value(Value::Bool(false)));
        }
        let stripped = vat.replace(['-', ' '], "");
        Ok(Ret::Value(Value::from(PK_VAT.is_match(&stripped))))
    }
}

method! {
    /// `check_vat_ro(self, vat)` (res_partner.py:2219): check Romanian VAT
    /// number that can be for example 'RO1234567897 or 'xyyzzaabbxxxx' or
    /// '9000xxxxxxxx'.
    ///
    /// - For xyyzzaabbxxxx, 'x' can be any number, 'y' is the two last digit
    ///   of a year (in the range 00...99), 'a' is a month, b is a day of the
    ///   month, the number 8 and 9 are Country or district code (For those
    ///   twos digits, we decided to let some flexibility to avoid
    ///   complexifying the regex and also for maintainability)
    /// - 9000xxxxxxxx, start with 9000 and then is filled by number In the
    ///   range 0...9
    ///
    /// Also stdum also checks the CUI or CIF (Romanian company identifier).
    /// So a number like '123456897' will pass.
    async fn check_vat_ro(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        if CHECK_TIN1_RO_NATURAL_PERSONS_RE.is_match(&vat) || CHECK_TIN2_RO_NATURAL_PERSONS_RE.is_match(&vat) {
            return Ok(Ret::Value(Value::Bool(true)));
        }
        todo!(
            "TODO(port): res_partner.py:2238 uses stdnum.util.get_cc_module('ro', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_rs(self, vat)` (res_partner.py:2241): VAT validation in
    /// Serbia.
    async fn check_vat_rs(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let _vat = vat.strip_prefix("RS").unwrap_or(&vat);
        todo!(
            "TODO(port): res_partner.py:2243 uses stdnum.util.get_cc_module('rs', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_me(self, vat)` (res_partner.py:2246): VAT validation in
    /// Montenegro: the 8-digit PIB, alone or prefixed with ME (Art. 55 of the
    /// VAT law).
    async fn check_vat_me(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let upper = vat.to_uppercase();
        let _vat = upper.strip_prefix("ME").unwrap_or(&upper);
        todo!(
            "TODO(port): res_partner.py:2248 uses stdnum.util.get_cc_module('me', 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_sa(self, vat)` (res_partner.py:2253): check company VAT TIN
    /// according to ZATCA specifications: The VAT number should start and
    /// begin with a '3' and be 15 digits long.
    async fn check_vat_sa(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(CHECK_VAT_SA_RE.is_match(&vat))))
    }
}

method! {
    /// `check_vat_th(self, vat)` (res_partner.py:2260).
    async fn check_vat_th(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): res_partner.py:2261 uses stdnum.util.get_cc_module('th', 'tin').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_tr(self, vat)` (res_partner.py:2265): VAT validation in
    /// Turkey.
    async fn check_vat_tr(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        todo!(
            "TODO(port): res_partner.py:2266 uses stdnum.util.get_cc_module('tr', 'tckimlik'/'vkn').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `check_vat_tw(self, vat)` (res_partner.py:2268): since Feb. 2025, due
    /// to the imminent exhaustion of the UBN numbers, the validation logic
    /// was changed from using a division by 10 for the final check to using a
    /// division by 5, making numbers that were previously invalid now valid.
    ///
    /// The stdnum implementation of the VAT validation is not up to date with
    /// this latest update, so we implement our own validation to support these
    /// new valid UBNs.
    async fn check_vat_tw(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // vat = stdnum.util.get_cc_module("tw", "vat").compact(vat)
        let vat = util_clean(&vat, " -.");
        if vat.chars().count() != 8 || !vat.chars().all(|c| c.is_ascii_digit()) {
            return Ok(Ret::Value(Value::Bool(false))); // The length is fixed, and we will expect it to be 8 in the following checks.
        }
        let logic_multiplier = [1i64, 2, 1, 2, 1, 2, 4, 1]; // This multiplier is set by the official validation logic.
        // Multiply each of the 8 digits of the VAT number by the corresponding
        // digit of the logic multiplier. For the next steps, we will need to
        // sum the results. For a two-digit product like 20, you would add its
        // digits (2 + 0) to the total sum, so we convert the sums here to
        // strings in order to make it easier later on.
        let products: Vec<String> = logic_multiplier
            .iter()
            .zip(vat.chars())
            .map(|(a, b)| (a * (b as i64 - '0' as i64)).to_string())
            .collect();
        if !vat[6..7].eq("7") {
            // If the 7th number is not 7, we simply sum everything and check
            // that the result is divisible by 5.
            let checksum: i64 = products.concat().chars().map(|d| d as i64 - '0' as i64).sum();
            return Ok(Ret::Value(Value::from(checksum % 5 == 0)));
        }
        // If the 7th number is 7, we calculate two sums:
        // z1: Calculate the total sum where the 7th position's contribution is
        //     taken as 1.
        // z2: Calculate the total sum where the 7th position's contribution is
        //     taken as 0.
        // The VAT number is valid if either Z1 or Z2 (or both) is evenly
        // divisible by 5.
        let base: i64 = format!("{}{}", products[0..6].concat(), products[7])
            .chars()
            .map(|d| d as i64 - '0' as i64)
            .sum();
        Ok(Ret::Value(Value::from((base + 1) % 5 == 0 || base % 5 == 0)))
    }
}

method! {
    /// `check_vat_ua(self, vat)` (res_partner.py:2299).
    async fn check_vat_ua(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let stripped = vat.strip_prefix("UA").unwrap_or(&vat);
        Ok(Ret::Value(Value::from(matches!(stripped.chars().count(), 8 | 10 | 12))))
    }
}

method! {
    /// `check_vat_uy(self, vat)` (res_partner.py:2302): taken from
    /// python-stdnum's master branch, as the release doesn't handle RUT
    /// numbers starting with 22.
    /// origin https://github.com/arthurdejong/python-stdnum/blob/master/stdnum/uy/rut.py
    /// FIXME Can be removed when python-stdnum does a new release.
    async fn check_vat_uy(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // split_vat(vat, default_country_code='UY') -- the stdnum
        // normalization step of odoo_tools::business_data::split_vat is still
        // a todo!() there (country code 'UY' is not in its exclusion list).
        let (_prefix, vat) = odoo_tools::business_data::split_vat(&vat, "UY");
        Ok(Ret::Value(Value::from(
            !vat.is_empty()
                && vat.chars().all(|c| c.is_ascii_digit()) // InvalidFormat
                && vat.chars().count() == 12 // InvalidLength
                && "01" <= &vat[0..2] && &vat[0..2] <= "22" // InvalidComponent
                && &vat[2..8] != "000000"
                && &vat[8..11] == "001"
                && vat[vat.len() - 1..] == calc_check_digit(&vat), // Invalid Check Digit
        )))
    }
}

method! {
    /// `check_vat_uz(self, vat)` (res_partner.py:2324).
    async fn check_vat_uz(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(
            !vat.is_empty()
                && vat.chars().all(|c| c.is_ascii_digit())
                && matches!(vat.chars().count(), 9 | 14),
        )))
    }
}

method! {
    /// `check_vat_ve(self, vat)` (res_partner.py:2327):
    /// https://tin-check.com/en/venezuela/
    /// https://techdocs.broadcom.com/us/en/symantec-security-software/information-security/data-loss-prevention/15-7/About-content-packs/What-s-included-in-Content-Pack-2021-02/Updated-data-identifiers-in-Content-Pack-2021-02/venezuela-national-identification-number-v115451096-d327e108002-CP2021-02.html
    /// Sources last visited on 2022-12-09.
    ///
    /// VAT format: (kind - 1 letter)(identifier number - 8-digit number)
    /// (check digit - 1 digit). The Python regex uses conditional groups
    /// ((?(group)...)) which the `regex` crate does not support; the three
    /// separator shapes it allows are written as alternatives:
    /// `12345678`, `-12345678-` and `-12.345.678-`.
    async fn check_vat_ve(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        static VAT_RE: LazyLock<Regex> = LazyLock::new(|| {
            Regex::new(r"(?i)^([vecjpg])(\d{8}|-\d{8}-|-\d{2}\.\d{3}\.\d{3}-)(\d)$").unwrap()
        });
        let Some(m) = VAT_RE.captures(&vat) else {
            return Ok(Ret::Value(Value::Bool(false)));
        };
        let kind = m[1].to_lowercase();
        let identifier_number = m[2].replace(['-', '.'], "");
        let check_digit: i64 = m[3].parse().unwrap_or(-1);

        let kind_digit = match kind.as_str() {
            "v" => 1,           // Venezuela citizenship
            "e" => 2,           // Foreigner
            "c" | "j" => 3,     // Township/Communal Council or Legal entity
            "p" => 4,           // Passport
            _ => 5,             // Government ('g')
        };

        // === Checksum validation ===
        let multipliers = [3i64, 2, 7, 6, 5, 4, 3, 2];
        let mut checksum = kind_digit * 4;
        checksum += identifier_number
            .chars()
            .zip(multipliers)
            .map(|(n, m)| (n as i64 - '0' as i64) * m)
            .sum::<i64>();

        let mut checksum_digit = 11 - checksum % 11;
        if checksum_digit > 9 {
            checksum_digit = 0;
        }

        Ok(Ret::Value(Value::from(check_digit == checksum_digit)))
    }
}

method! {
    /// `check_vat_vn(self, vat)` (res_partner.py:2381): VAT format validator
    /// for Vietnam.
    ///
    /// Supported formats:
    /// - 10-digit format (Enterprise tax ID): e.g., 0101243150
    /// - 13-digit format with branch suffix: e.g., 0101243150-001
    /// - 12-digit format (Personal ID / Citizen ID - CCCD): e.g., 079123456789
    ///   (used as tax ID for individuals from July 1st, 2025)
    ///
    /// Note:
    /// - stdnum.vn.mst.validate() currently only supports 10- and 13-digit
    ///   VAT numbers
    /// - and does not accept the 12-digit personal tax ID (CCCD) format
    ///   introduced from 01/07/2025.
    /// - This helper provides a lightweight format-level validator for use in
    ///   the meantime.
    /// - Can be removed once stdnum.vn.mst adds CCCD support.
    async fn check_vat_vn(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(check_vat_vn_regex(&vat))))
    }
}

method! {
    /// `format_vat_al(self, vat)` (res_partner.py:2399).
    async fn format_vat_al(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // split_vat(vat) -- the stdnum normalization step of
        // odoo_tools::business_data::split_vat is still a todo!() there.
        let (_vat_prefix, vat_number) = odoo_tools::business_data::split_vat(&vat, "");
        let _ = vat_number;
        todo!(
            "TODO(port): res_partner.py:2401 uses stdnum.util.get_cc_module('al', 'nipt').compact \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `format_vat_ca(self, vat)` (res_partner.py:2405): normalize the case of
    /// a Canadian Business Number (BN).
    ///
    /// Two forms are accepted:
    ///   9 digits, the business number itself, for example 123456782
    ///   9 digits followed by a 2 letter program identifier and a 4 digit
    ///   reference number, for example 123456782RT0001
    ///
    /// The program identifier tells which account the number refers to.
    /// RT is goods and services tax, RP is payroll, RC is corporate income
    /// tax and RM is import and export. It is always written in upper case,
    /// but stdnum keeps the case as it was typed and then rejects a lower
    /// case identifier, so upper case the number before compacting it.
    async fn format_vat_ca(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let _vat = vat.to_uppercase();
        todo!(
            "TODO(port): res_partner.py:2419 uses stdnum.get_cc_module('ca', 'bn').compact \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `format_vat_ch(self, vat)` (res_partner.py:2421).
    async fn format_vat_ch(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let _formatted_input = format!("CH{vat}");
        todo!(
            "TODO(port): res_partner.py:2422 uses stdnum.util.get_cc_module('ch', 'vat').format \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `format_vat_cl(self, vat)` (res_partner.py:2425): it is better to
    /// always have the -.
    async fn format_vat_cl(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let vat = vat
            .replace('.', "")
            .replace("CL", "")
            .replace(' ', "")
            .replace('-', "")
            .to_uppercase();
        let len = vat.chars().count();
        if len > 2 {
            let chars: Vec<char> = vat.chars().collect();
            let head: String = chars[..len - 1].iter().collect();
            return Ok(Ret::Value(Value::from(format!("{head}-{}", chars[len - 1]))));
        }
        Ok(Ret::Value(Value::from(vat.as_str())))
    }
}

method! {
    /// `format_vat_co(self, vat)` (res_partner.py:2432): it is better to
    /// always have the -.
    async fn format_vat_co(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let _ = vat;
        todo!(
            "TODO(port): res_partner.py:2434 uses stdnum.util.get_cc_module('co', 'vat').format \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `format_vat_eu(self, vat)` (res_partner.py:2440): foreign companies
    /// that trade with non-enterprises in the EU may have a VATIN starting
    /// with "EU" instead of a country code.
    async fn format_vat_eu(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(Value::from(vat.as_str())))
    }
}

method! {
    /// `format_vat_hu(self, vat)` (res_partner.py:2445): we put the - back as
    /// we require it for the EDI and the different parts will make it clear
    /// to the user.
    async fn format_vat_hu(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // split_vat(vat, default_country_code='hu') -- the stdnum normalization
        // step of odoo_tools::business_data::split_vat is still a todo!() there.
        let (_prefix, vat) = odoo_tools::business_data::split_vat(&vat, "hu");
        if CHECK_TIN_HU_COMPANIES_RE.is_match(&vat) {
            let chars: Vec<char> = vat.chars().collect();
            if chars.len() >= 11 {
                let head: String = chars[..8].iter().collect();
                return Ok(Ret::Value(Value::from(format!(
                    "{head}-{}-{}{}",
                    chars[8], chars[9], chars[10],
                ))));
            }
        }
        Ok(Ret::Value(Value::from(vat.as_str())))
    }
}

method! {
    /// `format_vat_is(self, vat)` (res_partner.py:2452).
    async fn format_vat_is(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        // split_vat(vat) -- the stdnum normalization step of
        // odoo_tools::business_data::split_vat is still a todo!() there.
        let (_vat_prefix, vat_number) = odoo_tools::business_data::split_vat(&vat, "");
        let _ = vat_number;
        todo!(
            "TODO(port): res_partner.py:2454 uses stdnum.util.get_cc_module('is_', 'vsk').compact \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `format_vat_pk(self, vat)` (res_partner.py:2458).
    async fn format_vat_pk(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let vat = vat.replace('-', "").replace(' ', "");
        let len = vat.chars().count();
        if len == 8 {
            let chars: Vec<char> = vat.chars().collect();
            let head: String = chars[..7].iter().collect();
            return Ok(Ret::Value(Value::from(format!("{head}-{}", chars[7]))));
        }
        if len == 13 {
            let chars: Vec<char> = vat.chars().collect();
            let head: String = chars[..5].iter().collect();
            let middle: String = chars[5..12].iter().collect();
            return Ok(Ret::Value(Value::from(format!("{head}-{middle}-{}", chars[12]))));
        }
        Ok(Ret::Value(Value::from(vat.as_str())))
    }
}

method! {
    /// `format_vat_sm(self, vat)` (res_partner.py:2466).
    async fn format_vat_sm(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let _formatted_input = format!("SM{vat}");
        todo!(
            "TODO(port): res_partner.py:2467 uses stdnum.util.get_cc_module('sm', 'vat').compact \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `format_vat_vn(self, vat)` (res_partner.py:2470): it is better to
    /// always have the -.
    async fn format_vat_vn(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        if CHECK_VAT_VN_COMPANIES_RE.is_match(&vat) {
            let _ = vat;
            todo!(
                "TODO(port): res_partner.py:2472 uses stdnum.util.get_cc_module('vn', 'vat').format \
                 (third-party library python-stdnum)"
            )
        } else {
            Ok(Ret::Value(Value::from(vat.as_str())))
        }
    }
}

method! {
    /// `is_valid_ruc_ec(self, vat)` (res_partner.py:2478).
    async fn is_valid_ruc_ec(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        let _ = recs;
        let len = vat.chars().count();
        Ok(Ret::Value(Value::from(
            matches!(len, 10 | 13) && vat.chars().all(|c| c.is_ascii_digit()),
        )))
    }
}

/// The `check_vat_*` / `format_vat_*` methods of this module, in the order of
/// the Python file.
pub(crate) fn vat_methods() -> Vec<Method> {
    vec![
        Method::new("_convert_hu_local_to_eu_vat", _convert_hu_local_to_eu_vat).model(),
        Method::new("_ie_check_char", _ie_check_char),
        Method::new("check_vat_al", check_vat_al),
        Method::new("check_vat_br", check_vat_br),
        Method::new("check_vat_ch", check_vat_ch),
        Method::new("check_vat_cr", check_vat_cr),
        Method::new("check_vat_de", check_vat_de),
        Method::new("check_vat_do", check_vat_do),
        Method::new("check_vat_ec", check_vat_ec),
        Method::new("check_vat_gr", check_vat_gr),
        Method::new("check_vat_gt", check_vat_gt),
        Method::new("check_vat_hu", check_vat_hu),
        Method::new("check_vat_id", check_vat_id),
        Method::new("check_vat_ie", check_vat_ie),
        Method::new("check_vat_il", check_vat_il),
        Method::new("check_vat_in", check_vat_in),
        Method::new("check_vat_jp", check_vat_jp),
        Method::new("check_vat_ma", check_vat_ma),
        Method::new("check_vat_mx", check_vat_mx),
        Method::new("check_vat_no", check_vat_no),
        Method::new("check_vat_pe", check_vat_pe),
        Method::new("check_vat_ph", check_vat_ph),
        Method::new("check_vat_pk", check_vat_pk),
        Method::new("check_vat_ro", check_vat_ro),
        Method::new("check_vat_rs", check_vat_rs),
        Method::new("check_vat_me", check_vat_me),
        Method::new("check_vat_sa", check_vat_sa),
        Method::new("check_vat_th", check_vat_th),
        Method::new("check_vat_tr", check_vat_tr),
        Method::new("check_vat_tw", check_vat_tw),
        Method::new("check_vat_ua", check_vat_ua),
        Method::new("check_vat_uy", check_vat_uy),
        Method::new("check_vat_uz", check_vat_uz),
        Method::new("check_vat_ve", check_vat_ve),
        Method::new("check_vat_vn", check_vat_vn),
        Method::new("format_vat_al", format_vat_al),
        Method::new("format_vat_ca", format_vat_ca),
        Method::new("format_vat_ch", format_vat_ch),
        Method::new("format_vat_cl", format_vat_cl),
        Method::new("format_vat_co", format_vat_co),
        Method::new("format_vat_eu", format_vat_eu),
        Method::new("format_vat_hu", format_vat_hu),
        Method::new("format_vat_is", format_vat_is),
        Method::new("format_vat_pk", format_vat_pk),
        Method::new("format_vat_sm", format_vat_sm),
        Method::new("format_vat_vn", format_vat_vn),
        Method::new("is_valid_ruc_ec", is_valid_ruc_ec),
    ]
}

// -------------------------------------------------------------------------
// Tests (the pure per-country logic, no database involved)
// -------------------------------------------------------------------------

#[cfg(test)]
mod tests {

/// A minimal `block_on` for the async tests: the unit crate has no `tokio`
/// dependency, and the futures of these tests never await real I/O (they run
/// against in-memory fixtures), so a poll loop with a no-op waker is enough.
fn block_on<F: std::future::Future>(fut: F) -> F::Output {
    use std::task::{Context, Poll, Wake, Waker};

    struct NoopWake;
    impl Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }
    let waker = Waker::from(Arc::new(NoopWake));
    let mut cx = Context::from_waker(&waker);
    let mut fut = Box::pin(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(output) => return output,
            Poll::Pending => std::thread::yield_now(),
        }
    }
}
    use super::*;
    use std::sync::Arc;

    use odoo_orm::environments::Environment;
    use odoo_orm::model_class::{MethodChain, ModelClass, ModelMeta};
    use odoo_orm::registry::Registry;

    /// An empty `res.partner` recordset carrying the methods of this unit
    /// (the per-country helpers and the identifier framework, which
    /// `_check_vat_number` belongs to), for calling the `check_vat_*` /
    /// `format_vat_*` model methods without a database (they are all
    /// `@api.model`-shaped: they never touch `self`).
    fn partner_recs() -> Records {
        let mut registry = Registry::init("base_res_partner_2_vat", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        for method in super::super::res_partner::ResPartner2.methods() {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("res.partner", Arc::new(class));
        let env = Environment::detached(Arc::new(registry));
        env.model("res.partner")
    }

    /// Call a model method with one string argument and get its truthiness.
    async fn check(recs: &Records, method: &str, vat: &str) -> bool {
        let ret = recs.call(method, &[v!(vat)], &Object::new()).await.unwrap();
        match ret {
            odoo_orm::method::Ret::Value(value) => value.is_truthy(),
            other => panic!("expected a value from {method}, got {other:?}"),
    }
    }

    /// Call a model method with one string argument and get its string value.
    async fn format(recs: &Records, method: &str, vat: &str) -> String {
        let ret = recs.call(method, &[v!(vat)], &Object::new()).await.unwrap();
        match ret {
            odoo_orm::method::Ret::Value(value) => value.as_str().unwrap_or_default().to_string(),
            other => panic!("expected a value from {method}, got {other:?}"),
        }
    }

    #[test]
    fn test_check_vat_ch() {
        block_on(async {
        let recs = partner_recs();
        // Python matches with `re.match`, which anchors at the start of the
        // string: a leading "CHE" is *not* skipped, only an "E"-prefixed
        // number matches the pattern.
        assert!(check(&recs, "check_vat_ch", "E-123.456.788 TVA").await);
        assert!(check(&recs, "check_vat_ch", "E-123.456.788 MWST").await);
        assert!(check(&recs, "check_vat_ch", "E123456788IVA").await);
        assert!(!check(&recs, "check_vat_ch", "E116271386MWST").await);
        assert!(!check(&recs, "check_vat_ch", "CHE-123.456.788 TVA").await);
        // The old format is not valid since 2014, and the english abbreviation
        // VAT is not valid
        assert!(!check(&recs, "check_vat_ch", "TVA 123456").await);
        assert!(!check(&recs, "check_vat_ch", "E-123.456.788 VAT").await);
        });
    }

    #[test]
    fn test_check_vat_cr() {
        block_on(async {
        let recs = partner_recs();
        // CEDULA JURIDICA: 10 digits
        assert!(check(&recs, "check_vat_cr", "3101012009").await);
        // CEDULA FISICA: 9 digits
        assert!(check(&recs, "check_vat_cr", "110101209").await);
        // any 10-digit number matches the NITE alternative
        assert!(check(&recs, "check_vat_cr", "0101012009").await);
        assert!(!check(&recs, "check_vat_cr", "123").await);
        assert!(!check(&recs, "check_vat_cr", "A12345678").await);
        });
    }

    #[test]
    fn test_check_vat_hu_regex_paths() {
        block_on(async {
        let recs = partner_recs();
        // xxxxxxxx-y-zz: the company shape
        assert!(check(&recs, "check_vat_hu", "12345678-1-11").await);
        assert!(check(&recs, "check_vat_hu", "12345678-3-11").await);
        // 8xxxxxxxxy: the individual TIN
        assert!(check(&recs, "check_vat_hu", "8071592153").await);
        // the EU format: the first 8 digits of the full VAT
        assert!(check(&recs, "check_vat_hu", "12345676").await);
        // the stdnum fallback of the Python method is a todo!() in the port
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            block_on(async { check(&recs, "check_vat_hu", "HU12345676").await })
        }));
        assert!(result.is_err(), "the stdnum fallback should be a todo!()");
        });
    }

    #[test]
    fn test_check_vat_id_format_paths() {
        block_on(async {
        let recs = partner_recs();
        // 16 digits not starting with a 0: no checksum
        assert!(check(&recs, "check_vat_id", "1234567890123456").await);
        assert!(!check(&recs, "check_vat_id", "1234").await);
        assert!(!check(&recs, "check_vat_id", "123456789012345A").await);
        });
    }

    #[test]
    fn test_check_vat_in() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_in", "12AAAAA1234AAZA").await); // Normal GSTIN
        assert!(check(&recs, "check_vat_in", "9922JPN29001OSU").await); // Revised NRI GSTIN
        assert!(check(&recs, "check_vat_in", "29AAAAA1234C1Z5").await); // TDS-like shape
        assert!(!check(&recs, "check_vat_in", "12AAAAA1234AAZA99").await); // too long
        assert!(!check(&recs, "check_vat_in", "12AAAAA1234AAZ").await); // 14 chars
        });
    }

    #[test]
    fn test_check_vat_ma() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_ma", "12345678").await);
        assert!(!check(&recs, "check_vat_ma", "1234567").await);
        assert!(!check(&recs, "check_vat_ma", "1234567A").await);
        });
    }

    #[test]
    fn test_check_vat_mx() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_mx", "GODE561231GR8").await);
        assert!(check(&recs, "check_vat_mx", "GODE-561231-GR8").await);
        // month 13 does not match the format
        assert!(!check(&recs, "check_vat_mx", "GODE561331GR8").await);
        // day 32 matches the format but is not a date
        assert!(!check(&recs, "check_vat_mx", "GODE560232GR8").await);
        });
    }

    #[test]
    fn test_check_vat_no() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_no", "123456785").await);
        assert!(check(&recs, "check_vat_no", "123456785MVA").await);
        assert!(!check(&recs, "check_vat_no", "NO123456785").await); // 11 chars, no MVA suffix
        assert!(!check(&recs, "check_vat_no", "123456784").await); // wrong check digit
        assert!(!check(&recs, "check_vat_no", "1234A6785").await); // not a number
        });
    }

    #[test]
    fn test_check_vat_pe() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_pe", "20507822470").await);
        assert!(!check(&recs, "check_vat_pe", "11111111111").await);
        assert!(!check(&recs, "check_vat_pe", "1234").await);
        });
    }

    #[test]
    fn test_check_vat_ph() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_ph", "123-456-789-123").await);
        assert!(check(&recs, "check_vat_ph", "123-456-789").await);
        assert!(!check(&recs, "check_vat_ph", "12-345").await);
        });
    }

    #[test]
    fn test_check_vat_pk() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_pk", "1234567").await);
        assert!(check(&recs, "check_vat_pk", "B594380").await);
        assert!(check(&recs, "check_vat_pk", "1234567-8").await);
        assert!(check(&recs, "check_vat_pk", "12345-1234567-8").await);
        assert!(check(&recs, "check_vat_pk", "1234567890123").await);
        assert!(!check(&recs, "check_vat_pk", "123").await);
        assert!(!check(&recs, "check_vat_pk", "").await);
        });
    }

    #[test]
    fn test_check_vat_sa() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_sa", "310175397400003").await);
        assert!(!check(&recs, "check_vat_sa", "31017539740000").await);
        assert!(!check(&recs, "check_vat_sa", "110175397400003").await);
        });
    }

    #[test]
    fn test_check_vat_tw() {
        block_on(async {
        let recs = partner_recs();
        for ubn in ["88117254", "12345601", "90183275"] {
            assert!(check(&recs, "check_vat_tw", ubn).await, "{ubn}");
        }
        for ubn in ["88117250", "12345600", "90183272", "1234567A"] {
            assert!(!check(&recs, "check_vat_tw", ubn).await, "{ubn}");
        }
        });
    }

    #[test]
    fn test_check_vat_ua() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_ua", "12345678").await);
        assert!(check(&recs, "check_vat_ua", "UA12345678").await);
        assert!(check(&recs, "check_vat_ua", "123456789012").await);
        assert!(!check(&recs, "check_vat_ua", "1234567").await);
        });
    }

    #[test]
    fn test_check_vat_uz() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_uz", "123456789").await);
        assert!(check(&recs, "check_vat_uz", "12345678901234").await);
        assert!(!check(&recs, "check_vat_uz", "12345678").await);
        });
    }

    #[test]
    fn test_check_vat_ve() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_ve", "V-12345678-1").await);
        assert!(check(&recs, "check_vat_ve", "V123456781").await);
        assert!(check(&recs, "check_vat_ve", "V-12.345.678-1").await);
        assert!(!check(&recs, "check_vat_ve", "V-12345678-2").await);
        assert!(!check(&recs, "check_vat_ve", "X-12345678-1").await);
        });
    }

    #[test]
    fn test_check_vat_vn() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "check_vat_vn", "000012345679").await); // individual (CCCD)
        assert!(check(&recs, "check_vat_vn", "0123457890").await); // enterprise
        assert!(check(&recs, "check_vat_vn", "0123457890-111").await); // branch
        assert!(!check(&recs, "check_vat_vn", "00001234567912").await);
        assert!(!check(&recs, "check_vat_vn", "10123457890").await);
        assert!(!check(&recs, "check_vat_vn", "0123457890-11134").await);
        });
    }

    #[test]
    fn test_format_vat_cl() {
        block_on(async {
        let recs = partner_recs();
        assert_eq!(format(&recs, "format_vat_cl", "CL 760864285").await, "76086428-5");
        assert_eq!(format(&recs, "format_vat_cl", "76086428-5").await, "76086428-5");
        assert_eq!(format(&recs, "format_vat_cl", "AB").await, "AB");
        });
    }

    #[test]
    fn test_format_vat_eu() {
        block_on(async {
        let recs = partner_recs();
        assert_eq!(format(&recs, "format_vat_eu", "EU528003646").await, "EU528003646");
        });
    }

    #[test]
    fn test_format_vat_pk() {
        block_on(async {
        let recs = partner_recs();
        assert_eq!(format(&recs, "format_vat_pk", "1234567-8").await, "1234567-8");
        assert_eq!(format(&recs, "format_vat_pk", "12345-1234567-8").await, "12345-1234567-8");
        assert_eq!(format(&recs, "format_vat_pk", "B594380").await, "B594380");
        });
    }

    #[test]
    fn test_is_valid_ruc_ec() {
        block_on(async {
        let recs = partner_recs();
        assert!(check(&recs, "is_valid_ruc_ec", "1792060346").await);
        assert!(check(&recs, "is_valid_ruc_ec", "1792060346001").await);
        assert!(!check(&recs, "is_valid_ruc_ec", "123").await);
        });
    }

    #[test]
    fn test_convert_hu_local_to_eu_vat() {
        block_on(async {
        let recs = partner_recs();
        let ret = recs
            .call("_convert_hu_local_to_eu_vat", &[v!("12345678-1-11")], &Object::new())
            .await
            .unwrap();
        let odoo_orm::method::Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.as_str(), Some("HU12345678"));
        // the individual shape matches neither the companies nor the European
        // regex of `_convert_hu_local_to_eu_vat`: False (only `check_vat_hu`
        // accepts it)
        let ret = recs
            .call("_convert_hu_local_to_eu_vat", &[v!("8071592153")], &Object::new())
            .await
            .unwrap();
        let odoo_orm::method::Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, Value::Bool(false));
        // the EU format: the first 8 digits of the full VAT
        let ret = recs
            .call("_convert_hu_local_to_eu_vat", &[v!("12345676")], &Object::new())
            .await
            .unwrap();
        let odoo_orm::method::Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.as_str(), Some("HU12345676"));
        // a "HU"-prefixed number matches nothing
        let ret = recs
            .call("_convert_hu_local_to_eu_vat", &[v!("HU12345676")], &Object::new())
            .await
            .unwrap();
        let odoo_orm::method::Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value, Value::Bool(false));
        });
    }

    #[test]
    fn test_ie_check_char() {
        assert_eq!(ie_check_char("1234567FA"), v!("E"));
        assert_eq!(ie_check_char("1234567W"), v!("T"));
        // a non-letter, non-space 8th character is invalid
        assert_eq!(ie_check_char("1234567!A"), Value::Int(-1));
        assert_eq!(ie_check_char("00000123W"), Value::Int(-1)); // the 8th char is '3'
        // zfill(8) pads on the left, to exactly 8 characters
        assert_eq!(ie_check_char("123W"), v!("P"));
        assert_eq!(ie_check_char("123W"), ie_check_char("0000123W"));
    }

    #[test]
    fn test_is_cnpj_valid() {
        // valid alphanumeric CNPJ (test_vat_numbers.py:255)
        assert!(is_cnpj_valid("12.ABC.345/01DE-35"));
        assert!(is_cnpj_valid("51494569013170"));
        // invalid checksum (test_vat_numbers.py:252)
        assert!(!is_cnpj_valid("49.233.848/0001-59"));
        // 14 zeros and the wrong length are refused
        assert!(!is_cnpj_valid("00000000000000"));
        assert!(!is_cnpj_valid("12.345.678/0001"));
    }

    #[test]
    fn test_calc_check_digit_uy() {
        assert_eq!(calc_check_digit("219999830019"), "9");
        assert_eq!(calc_check_digit("215521750017"), "7");
    }

    #[test]
    fn test_check_vat_number_dispatches_to_the_own_methods() {
        block_on(async {
        let recs = partner_recs();
        // res_partner.py:1533: a dedicated method wins over stdnum
        let ret = recs
            .call(
                "_check_vat_number",
                &[v!("no"), v!("123456785")],
                &Object::new(),
            )
            .await
            .unwrap();
        let odoo_orm::method::Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.is_truthy(), true);
        let ret = recs
            .call(
                "_check_vat_number",
                &[v!("no"), v!("123456784")],
                &Object::new(),
            )
            .await
            .unwrap();
        let odoo_orm::method::Ret::Value(value) = ret else { panic!("expected a value") };
        assert_eq!(value.is_truthy(), false);
        });
    }
}
