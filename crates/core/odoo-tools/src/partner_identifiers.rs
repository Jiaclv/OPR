//! Port of `odoo/tools/partner_identifiers.py` (unit: tools-e).
//!
//! Country tax/company/citizen identifier metadata and the generic helpers
//! around it (prefixing, deducing, normalization, error messages). The
//! per-country validation algorithms live in the third-party `stdnum`
//! package in Python and have no Rust equivalent yet: those call sites are
//! `todo!()` helpers named `stdnum_*` (see the list in the status file).
//!
//! The `_lt(...)` lazy-translation wrappers of the Python metadata become
//! plain strings (the English text is kept, per docs/PORTING_GUIDE.md).
//! `FR_AND_OVERSEAS_TERRITORIES` and `SEPA_COUNTRIES` are replicated from
//! `odoo/addons/base/models/res_country.py` (data constants); for the
//! integrator: switch to the base addon's copies once available.

use indexmap::IndexMap;
use once_cell::sync::Lazy;

use crate::partner_identifier_validation::{
    ae_tin_validate, at_en_validate, at_steuernummer_validate, hr_en_validate, it_cuc_validate,
    nl_kvk_validate, nl_oin_validate, pk_cn_validate, sg_uen_validate, strip_non_digits,
    th_branch_code_validate, ValidatorResult,
};

// -------------------------------------------------------------------------
// NAMING:
// - CN = citizen number (typically identification for individuals)
// - EN = enterprise number (typically what we used to have in company
//        registry, local identification)
// - TIN = tax identification number (TIN, GST and VAT number are typically
//        used to report taxes)
// - VAT = value added tax
// - GST = goods and services tax
// -------------------------------------------------------------------------

/// France and its overseas territories (DOM-TOM/DROM-COM), from
/// `odoo/addons/base/models/res_country.py`.
pub const FR_AND_OVERSEAS_TERRITORIES: &[&str] = &[
    "FR", "BL", "GF", "GP", "MF", "MQ", "NC", "PF", "PM", "RE", "TF", "WF", "YT",
];

/// From `odoo/addons/base/models/res_country.py`.
pub const SEPA_COUNTRIES: &[&str] = &[
    "AD", "AT", "AX", "BE", "BG", "BL", "CH", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR",
    "UK", "GF", "GG", "GI", "GP", "GR", "HR", "HU", "IE", "IM", "IS", "IT", "JE", "LI", "LT",
    "LU", "LV", "MC", "MF", "MQ", "MT", "NL", "NO", "PL", "PM", "PT", "RE", "RO", "SE", "SI",
    "SK", "SM", "VA", "YT",
];

/// The error type of the validators (stdnum's `ValidationError`).
pub use crate::partner_identifier_validation::IdentifierValidationError;

/// `validation_function` signature: normalize+validate, raise on failure.
pub type ValidationFn = fn(&str) -> ValidatorResult;

/// `format_function` signature (stdnum `format`).
pub type FormatFn = fn(&str) -> String;

/// `countries`: a list of country codes, or `False` in Python (identifier not
/// bound to a country).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Countries {
    #[default]
    None,
    List(&'static [&'static str]),
}

impl Countries {
    /// `metadata.get('countries') or []` â€” the codes, empty when `False`.
    pub fn codes(&self) -> &'static [&'static str] {
        match self {
            Countries::None => &[],
            Countries::List(codes) => codes,
        }
    }
}

/// One identifier metadata entry (a row of `TIN_METADATA` /
/// `ADDITIONAL_IDENTIFIERS_METADATA`).
#[derive(Debug, Clone, Default)]
pub struct IdentifierMetadata {
    pub sequence: Option<u32>,
    pub scheme: Option<&'static str>,
    pub label: Option<&'static str>,
    pub help: Option<&'static str>,
    pub placeholder: Option<&'static str>,
    pub examples: Vec<&'static str>,
    pub category: Option<&'static str>,
    pub countries: Countries,
    pub validation_function: Option<ValidationFn>,
    pub format_function: Option<FormatFn>,
    pub display_optional: Option<&'static str>,
    pub synced: Option<bool>,
}

// -------------------------------------------------------------------------
// stdnum validators without a Rust equivalent (todo!() helpers)
// -------------------------------------------------------------------------

/// `stdnum.au.abn.validate` â€” no Rust equivalent yet.
fn stdnum_au_abn_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:97 stdnum AU ABN validation has no Rust equivalent yet")
}

/// `stdnum.au.acn.validate` â€” no Rust equivalent yet.
fn stdnum_au_acn_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:5 stdnum AU ACN validation has no Rust equivalent yet")
}

/// `stdnum.au.acn.is_valid` â€” no Rust equivalent yet.
fn stdnum_au_acn_is_valid(_value: &str) -> bool {
    todo!("TODO(port): partner_identifiers.py:1034 stdnum AU ACN validation has no Rust equivalent yet")
}

/// `stdnum.au.acn.to_abn` â€” no Rust equivalent yet.
fn stdnum_au_acn_to_abn(_value: &str) -> String {
    todo!("TODO(port): partner_identifiers.py:1035 stdnum AU ACN to_abn has no Rust equivalent yet")
}

/// `stdnum.gb.vat.validate` â€” no Rust equivalent yet.
fn stdnum_gb_vat_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:208 stdnum GB VAT validation has no Rust equivalent yet")
}

/// `stdnum.ean.validate` â€” no Rust equivalent yet.
fn stdnum_ean_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:55 stdnum EAN validation has no Rust equivalent yet")
}

/// `stdnum.be.vat.validate` â€” no Rust equivalent yet.
fn stdnum_be_vat_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:540 stdnum BE VAT validation has no Rust equivalent yet")
}

/// `stdnum.ch.uid.validate` â€” no Rust equivalent yet.
fn stdnum_ch_uid_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:551 stdnum CH UID validation has no Rust equivalent yet")
}

/// `stdnum.dk.cvr.validate` â€” no Rust equivalent yet.
fn stdnum_dk_cvr_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:597 stdnum DK CVR validation has no Rust equivalent yet")
}

/// `stdnum.ee.registrikood.validate` â€” no Rust equivalent yet.
fn stdnum_ee_en_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:617 stdnum EE registrikood validation has no Rust equivalent yet")
}

/// `stdnum.fi.ytunnus.validate` â€” no Rust equivalent yet.
fn stdnum_fi_en_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:640 stdnum FI ytunnus validation has no Rust equivalent yet")
}

/// `stdnum.fr.siren.validate` â€” no Rust equivalent yet.
fn stdnum_fr_siren_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:659 stdnum FR siren validation has no Rust equivalent yet")
}

/// `stdnum.fr.siret.validate` â€” no Rust equivalent yet.
fn stdnum_fr_siret_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:670 stdnum FR siret validation has no Rust equivalent yet")
}

/// `stdnum.fr.siret.to_siren` â€” no Rust equivalent yet.
fn stdnum_fr_siret_to_siren(_value: &str) -> String {
    todo!("TODO(port): partner_identifiers.py:1041 stdnum FR siret to_siren has no Rust equivalent yet")
}

/// `stdnum.ie.pps.validate` â€” no Rust equivalent yet.
fn stdnum_ie_ppsn_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:718 stdnum IE PPS validation has no Rust equivalent yet")
}

/// `stdnum.jp.cn.validate` â€” no Rust equivalent yet.
fn stdnum_jp_en_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:737 stdnum JP corporate number validation has no Rust equivalent yet")
}

/// `stdnum.lei.validate` â€” no Rust equivalent yet.
fn stdnum_lei_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:751 stdnum LEI validation has no Rust equivalent yet")
}

/// `stdnum.lv.pvn.validate` â€” no Rust equivalent yet.
fn stdnum_lv_en_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:786 stdnum LV PVN validation has no Rust equivalent yet")
}

/// `stdnum.ma.ice.validate` â€” no Rust equivalent yet.
fn stdnum_ma_ice_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:795 stdnum MA ICE validation has no Rust equivalent yet")
}

/// `stdnum.no.orgnr.validate` â€” no Rust equivalent yet.
fn stdnum_no_en_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:854 stdnum NO orgnr validation has no Rust equivalent yet")
}

/// `stdnum.ro.cui.validate` â€” no Rust equivalent yet.
fn stdnum_ro_cui_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:890 stdnum RO CUI validation has no Rust equivalent yet")
}

/// `stdnum.se.orgnr.validate` â€” no Rust equivalent yet.
fn stdnum_se_en_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:906 stdnum SE orgnr validation has no Rust equivalent yet")
}

/// `stdnum.se.orgnr.format` â€” no Rust equivalent yet.
fn stdnum_se_en_format(_value: &str) -> String {
    todo!("TODO(port): partner_identifiers.py:907 stdnum SE orgnr format has no Rust equivalent yet")
}

/// `GLN_SHARED_VALS`: placeholder and validation function shared by the
/// GLN-based identifiers.
fn gln_shared_vals() -> IdentifierMetadata {
    IdentifierMetadata {
        placeholder: Some("9780471117094"),
        validation_function: Some(stdnum_ean_validate),
        ..Default::default()
    }
}

pub const TIN_CATEGORIES: &[&str] = &["TIN", "VAT", "GST"];
pub const INDIVIDUAL_CATEGORIES: &[&str] = &["CN"]; // natural persons
pub const COMPANY_CATEGORIES: &[&str] = &["TIN", "VAT", "GST", "EN"]; // legal entities (tax + enterprise numbers)

/// `TIN_METADATA`: the main tax identifier of each country.
pub static TIN_METADATA: Lazy<IndexMap<&'static str, IdentifierMetadata>> = Lazy::new(|| {
    let mut m = IndexMap::new();
    macro_rules! add {
        ($key:literal, $($field:ident : $value:expr),* $(,)?) => {
            m.insert($key, IdentifierMetadata { $($field: $value,)* ..Default::default() });
        };
    }
    // NRT â€” https://www.oecd.org/tax/automatic-exchange/crs-implementation-and-assistance/tax-identification-numbers/Andorra-TIN.pdf
    add!("AD_VAT", scheme: Some("9922"), placeholder: Some("U132950X"), category: Some("VAT"), countries: Countries::List(&["AD"]));
    // 15-digit TRN; the 10-digit TIN (Peppol) is in additional_identifiers
    add!("AE_TRN", sequence: Some(10), category: Some("TIN"), countries: Countries::List(&["AE"]));
    // NIPT
    add!("AL_TIN", scheme: Some("9923"), placeholder: Some("ALJ91402501L"), category: Some("TIN"), countries: Countries::List(&["AL"]));
    add!("AR_CUIT", sequence: Some(10), placeholder: Some("20055361682"), category: Some("TIN"), countries: Countries::List(&["AR"]));
    add!("AT_VAT", scheme: Some("9914"), placeholder: Some("ATU12345675"), category: Some("VAT"), countries: Countries::List(&["AT"]));
    add!("AU_ABN", scheme: Some("0151"), placeholder: Some("83 914 571 673"), category: Some("GST"), validation_function: Some(stdnum_au_abn_validate), countries: Countries::List(&["AU"]));
    add!("BA_VAT", scheme: Some("9924"), category: Some("VAT"), countries: Countries::List(&["BA"]));
    add!("BE_VAT", scheme: Some("9925"), placeholder: Some("BE0477472701"), category: Some("VAT"), countries: Countries::List(&["BE"]));
    add!("BG_VAT", scheme: Some("9926"), placeholder: Some("BG1234567892"), category: Some("VAT"), countries: Countries::List(&["BG"]));
    // CNPJ
    add!("BR_TIN", label: Some("CNPJ"), placeholder: Some("16.727.230/0001-97"), help: Some("Brazilian company identification number. 14 digits."), category: Some("TIN"), countries: Countries::List(&["BR"]));
    add!("CH_VAT", scheme: Some("9927"), placeholder: Some("CHE-123.456.788 TVA or CHE-123.456.788 MWST or CHE-123.456.788 IVA"), category: Some("VAT"), countries: Countries::List(&["CH"]));
    add!("CL_RUT", placeholder: Some("76086428-5"), category: Some("TIN"), countries: Countries::List(&["CL"]));
    add!("CO_NIT", placeholder: Some("213123432-1"), category: Some("TIN"), countries: Countries::List(&["CO"]));
    add!("CR_CPJ", placeholder: Some("3101012009"), category: Some("TIN"), countries: Countries::List(&["CR"]));
    add!("CY_VAT", scheme: Some("9928"), placeholder: Some("CY10259033P"), category: Some("VAT"), countries: Countries::List(&["CY"]));
    add!("CZ_VAT", scheme: Some("9929"), placeholder: Some("CZ12345679"), category: Some("VAT"), countries: Countries::List(&["CZ"]));
    add!("DE_VAT", scheme: Some("9930"), placeholder: Some("DE123456788 or 12/345/67890"), category: Some("VAT"), countries: Countries::List(&["DE"]));
    // Same number as the CVR, but always prefixed.
    add!("DK_VAT", placeholder: Some("DK12345674"), category: Some("VAT"), countries: Countries::List(&["DK"]));
    add!("DO_RNC", placeholder: Some("1-01-85004-3 or 101850043"), category: Some("TIN"), countries: Countries::List(&["DO"]));
    add!("EC_RUC", label: Some("RUC"), placeholder: Some("1792060346001 or 1792060346"), category: Some("TIN"), countries: Countries::List(&["EC"]));
    // KMKR
    add!("EE_VAT", scheme: Some("9931"), placeholder: Some("EE123456780"), category: Some("VAT"), countries: Countries::List(&["EE"]));
    // NIF
    add!("ES_VAT", scheme: Some("9920"), placeholder: Some("ESA12345674"), category: Some("VAT"), countries: Countries::List(&["ES"]));
    add!("FI_VAT", scheme: Some("0213"), placeholder: Some("FI12345671"), category: Some("VAT"), countries: Countries::List(&["FI", "AX"]));
    add!("FR_VAT", scheme: Some("9957"), placeholder: Some("FR23334175221"), category: Some("VAT"), countries: Countries::List(FR_AND_OVERSEAS_TERRITORIES));
    add!("GB_VAT", scheme: Some("9932"), placeholder: Some("GB123456782 or XI123456782"), category: Some("VAT"), validation_function: Some(stdnum_gb_vat_validate), countries: Countries::List(&["GB"]));
    add!("GR_VAT", scheme: Some("9933"), placeholder: Some("EL123456783"), category: Some("VAT"), countries: Countries::List(&["GR"]));
    add!("GT_NIT", placeholder: Some("576937K"), category: Some("TIN"), countries: Countries::List(&["GT"]));
    add!("HR_VAT", scheme: Some("9934"), placeholder: Some("HR01234567896"), category: Some("VAT"), countries: Countries::List(&["HR"]));
    // Local Tax ID; the EU VAT is in additional_identifiers
    add!("HU_TIN", sequence: Some(20), label: Some("Hungarian Tax ID"), placeholder: Some("12345678-1-11"), category: Some("TIN"), countries: Countries::List(&["HU"]));
    add!("ID_TIN", placeholder: Some("1234567890123456"), category: Some("TIN"), countries: Countries::List(&["ID"]));
    add!("IE_VAT", scheme: Some("9935"), placeholder: Some("IE1234567FA"), category: Some("VAT"), countries: Countries::List(&["IE"]));
    add!("IL_VAT", placeholder: Some("XXXXXXXXX [9 digits] and it should respect the Luhn algorithm checksum"), category: Some("VAT"), countries: Countries::List(&["IL"]));
    add!("IN_GST", placeholder: Some("12AAAAA1234AAZA"), category: Some("GST"), countries: Countries::List(&["IN"]));
    add!("IS_VAT", scheme: Some("0196"), placeholder: Some("IS062199"), category: Some("VAT"), countries: Countries::List(&["IS"]));
    add!("IT_VAT", scheme: Some("0211"), label: Some("IVA"), placeholder: Some("IT12345670017"), category: Some("VAT"), countries: Countries::List(&["IT"]));
    add!("JP_TIN", scheme: Some("0221"), label: Some("IIN"), placeholder: Some("T7000012050002"), category: Some("TIN"), countries: Countries::List(&["JP"]));
    add!("KR_TIN", placeholder: Some("123-45-67890 or 1234567890"), category: Some("TIN"), countries: Countries::List(&["KR"]));
    add!("LI_VAT", scheme: Some("9936"), category: Some("VAT"), countries: Countries::List(&["LI"]));
    add!("LT_VAT", scheme: Some("9937"), placeholder: Some("LT123456715"), category: Some("VAT"), countries: Countries::List(&["LT"]));
    add!("LU_VAT", scheme: Some("9938"), placeholder: Some("LU12345613"), category: Some("VAT"), countries: Countries::List(&["LU"]));
    add!("LV_VAT", scheme: Some("9939"), placeholder: Some("LV41234567891"), category: Some("VAT"), countries: Countries::List(&["LV"]));
    add!("MA_TIN", placeholder: Some("12345678"), category: Some("TIN"), countries: Countries::List(&["MA"]));
    add!("MC_VAT", scheme: Some("9940"), placeholder: Some("FR53000004605"), category: Some("VAT"), countries: Countries::List(&["MC"]));
    add!("ME_VAT", scheme: Some("9941"), placeholder: Some("02655284"), category: Some("VAT"), countries: Countries::List(&["ME"]));
    add!("MK_VAT", scheme: Some("9942"), placeholder: Some("MK4057009501106"), category: Some("VAT"), countries: Countries::List(&["MK"]));
    add!("MT_VAT", scheme: Some("9943"), placeholder: Some("MT12345634"), category: Some("VAT"), countries: Countries::List(&["MT"]));
    add!("MX_RFC", placeholder: Some("GODE561231GR8"), category: Some("TIN"), countries: Countries::List(&["MX"]));
    add!("NG_VAT", scheme: Some("0244"), category: Some("VAT"), countries: Countries::List(&["NG"]));
    add!("NL_VAT", scheme: Some("9944"), placeholder: Some("NL123456782B90"), category: Some("VAT"), countries: Countries::List(&["NL"]));
    add!("NO_VAT", placeholder: Some("NO123456785"), category: Some("VAT"), countries: Countries::List(&["NO"]));
    add!("NZ_GST", placeholder: Some("49-098-576 or 49098576"), category: Some("GST"), countries: Countries::List(&["NZ"]));
    add!("PA_RUC", sequence: Some(1), label: Some("RUC"), help: Some("Registro Ãšnico de Contribuyentes: the DGI tax ID for companies and registered individuals."), category: Some("TIN"), countries: Countries::List(&["PA"]));
    add!("PE_RUC", placeholder: Some("10XXXXXXXXY or 20XXXXXXXXY or 15XXXXXXXXY or 16XXXXXXXXY or 17XXXXXXXXY"), category: Some("TIN"), countries: Countries::List(&["PE"]));
    add!("PH_TIN", placeholder: Some("123-456-789-123"), category: Some("TIN"), countries: Countries::List(&["PH"]));
    // NIP
    add!("PL_VAT", scheme: Some("9945"), placeholder: Some("PL1234567883"), category: Some("VAT"), countries: Countries::List(&["PL"]));
    // NIF
    add!("PT_VAT", scheme: Some("9946"), placeholder: Some("PT123456789"), category: Some("VAT"), countries: Countries::List(&["PT"]));
    add!("RO_VAT", scheme: Some("9947"), placeholder: Some("RO1234567897 or 8001011234567 or 9000123456789"), category: Some("VAT"), countries: Countries::List(&["RO"]));
    add!("RS_VAT", scheme: Some("9948"), placeholder: Some("RS101134702"), category: Some("VAT"), countries: Countries::List(&["RS"]));
    add!("RU_TIN", placeholder: Some("123456789047"), category: Some("TIN"), countries: Countries::List(&["RU"]));
    add!("SA_GST", placeholder: Some("310175397400003 [Fifteen digits, first and last digits should be \"3\"]"), category: Some("GST"), countries: Countries::List(&["SA"]));
    add!("SE_VAT", scheme: Some("9955"), placeholder: Some("SE123456789701"), category: Some("VAT"), countries: Countries::List(&["SE"]));
    // Note: For most companies registered after 2009, the GST Registration
    // Number is identical to their UEN.
    add!("SG_GST", sequence: Some(10), placeholder: Some("00192200M"), category: Some("GST"), countries: Countries::List(&["SG"]));
    add!("SI_VAT", scheme: Some("9949"), placeholder: Some("SI12345679"), category: Some("VAT"), countries: Countries::List(&["SI"]));
    add!("SK_VAT", scheme: Some("9950"), placeholder: Some("SK2022749619"), category: Some("VAT"), countries: Countries::List(&["SK"]));
    add!("SM_VAT", scheme: Some("9951"), placeholder: Some("SM24165"), category: Some("VAT"), countries: Countries::List(&["SM"]));
    add!("TH_VAT", placeholder: Some("1234545678781"), category: Some("VAT"), countries: Countries::List(&["TH"]));
    add!("TR_VAT", scheme: Some("9952"), placeholder: Some("11111111111 (NIN) or 2222222222 (VKN)"), category: Some("VAT"), countries: Countries::List(&["TR"]));
    // stdnum.ua.rntrc
    add!("UA_TIN", placeholder: Some("12345678 or UA12345678 (EDRPOU), 1234567890 (RNOPP) or 123456789012 (IPN)"), category: Some("TIN"), countries: Countries::List(&["UA"]));
    add!("US_TIN", scheme: Some("9959"), placeholder: Some("123-45-6789"), category: Some("TIN"), countries: Countries::List(&["US"]));
    add!("UY_RUT", placeholder: Some("211003420017"), category: Some("TIN"), countries: Countries::List(&["UY"]));
    add!("VA_VAT", scheme: Some("9953"), category: Some("VAT"), countries: Countries::List(&["VA"]));
    add!("VE_RIF", placeholder: Some("V-12345678-1, V123456781, V-12.345.678-1"), category: Some("TIN"), countries: Countries::List(&["VE"]));
    add!("XI_TIN", placeholder: Some("XI123456782"), category: Some("TIN"), countries: Countries::List(&["XI"]));
    m
});

/// `ADDITIONAL_IDENTIFIERS_METADATA`: the additional identifiers, by country
/// or international.
pub static ADDITIONAL_IDENTIFIERS_METADATA: Lazy<IndexMap<&'static str, IdentifierMetadata>> = Lazy::new(|| {
    let mut m = IndexMap::new();
    macro_rules! add {
        ($key:literal, $($field:ident : $value:expr),* $(,)?) => {
            m.insert($key, IdentifierMetadata { $($field: $value,)* ..Default::default() });
        };
    }
    // The first 10 digits of the TRN, deduced from AE_TRN
    add!("AE_TIN", sequence: Some(20), scheme: Some("0235"), label: Some("TIN"), help: Some("UAE Tax Identification Number. If your business is VAT-registered, this is the first 10 digits of your 15-digit TRN."), placeholder: Some("1001234567"), category: Some("TIN"), validation_function: Some(ae_tin_validate), countries: Countries::List(&["AE"]));
    add!("AT_EN", sequence: Some(10), scheme: Some("9915"), label: Some("Company ID"), help: Some("Austrian Commercial Register Number (Firmenbuchnummer)."), placeholder: Some("199081t"), examples: vec!["123456a"], category: Some("EN"), validation_function: Some(at_en_validate), countries: Countries::List(&["AT"]));
    add!("AT_STEUERNUMMER", label: Some("Steuernummer"), help: Some("Austrian Steuernummer/Abgabenkontonummer (FBN)."), placeholder: Some("59-119/9013"), examples: vec!["59-119/9013", "591199013"], category: Some("TIN"), validation_function: Some(at_steuernummer_validate), countries: Countries::List(&["AT"]));
    add!("AU_ACN", sequence: Some(10), label: Some("ACN"), help: Some("Australian Company Number."), placeholder: Some("004085616"), category: Some("EN"), validation_function: Some(stdnum_au_acn_validate), countries: Countries::List(&["AU"]));
    add!("BE_CN", sequence: Some(100), label: Some("Citizen Identification"), help: Some("Belgian national identification number."), placeholder: Some("12.34.55-555.6"), category: Some("CN"), countries: Countries::List(&["BE"]));
    add!("BE_EN", sequence: Some(10), scheme: Some("0208"), label: Some("BCE/KBO"), help: Some("Belgian Crossroads Bank for Enterprises number."), placeholder: Some("0477472701"), category: Some("EN"), validation_function: Some(stdnum_be_vat_validate), countries: Countries::List(&["BE"]));
    add!("CH_EN", sequence: Some(10), scheme: Some("0183"), label: Some("UIDB"), help: Some("Swiss company identification number (UIDB)."), placeholder: Some("CHE-100.155.212"), category: Some("EN"), validation_function: Some(stdnum_ch_uid_validate), countries: Countries::List(&["CH"]));
    add!("CZ_EN", sequence: Some(10), label: Some("IÄŒO"), help: Some("Czech business identification number (IÄŒO)."), placeholder: Some("12345678"), category: Some("EN"), countries: Countries::List(&["CZ"]));
    add!("DE_GEBA", sequence: Some(10), scheme: Some("0246"), label: Some("GEBA"), help: Some("German Electronic Business Address."), countries: Countries::List(&["DE"]));
    add!("DE_HRB", sequence: Some(20), label: Some("HRB Nr"), help: Some("German Commercial Register (Handelsregister) number."), placeholder: Some("0123456789"), category: Some("EN"), countries: Countries::List(&["DE"]));
    // EDI specific to invoice to government
    add!("DE_LTW", sequence: Some(200), scheme: Some("0204"), label: Some("Leitweg-ID"), help: Some("Routing ID for invoicing German public authorities."), placeholder: Some("991-03730-19"), display_optional: Some("hide"), countries: Countries::List(&["DE"]));
    // All companies have a CVR number, prefixed or not with "DK".
    // Refers to the legal entity.
    add!("DK_CVR", sequence: Some(10), scheme: Some("0184"), label: Some("CVR"), help: Some("Danish Central Business Register number."), placeholder: Some("58403288"), category: Some("EN"), validation_function: Some(stdnum_dk_cvr_validate), countries: Countries::List(&["DK"]));
    // A company might have multiple SE number for each department, prefixed
    // or not with "DK". Can be used in a VAT context if prefixed with "DK".
    // Refers to the tax entity.
    add!("DK_SE", sequence: Some(20), scheme: Some("0198"), help: Some("Danish tax entity number (SE-nummer)."), label: Some("SE"), countries: Countries::List(&["DK"]));
    add!("EE_EN", sequence: Some(10), scheme: Some("0191"), label: Some("Registrikood"), help: Some("Estonian business registry code."), placeholder: Some("12345678"), category: Some("EN"), validation_function: Some(stdnum_ee_en_validate), countries: Countries::List(&["EE"]));
    add!("EG_NIN", sequence: Some(10), category: Some("CN"), label: Some("National ID"), help: Some("Egyptian National ID (14 digits) used to identify individuals."), placeholder: Some("12345678901234"), countries: Countries::List(&["EG"]));
    add!("ES_EN", label: Some("Company ID"), category: Some("EN"), countries: Countries::List(&["ES"]));
    add!("FI_EN", sequence: Some(10), scheme: Some("0216"), label: Some("Business ID"), help: Some("Business ID (Y-tunnus)."), placeholder: Some("8763054-9"), category: Some("EN"), validation_function: Some(stdnum_fi_en_validate), countries: Countries::List(&["FI", "AX"]));
    // EDI specific - French PDP/AP
    add!("FR_CTC", sequence: Some(30), scheme: Some("0225"), label: Some("France FRCTC Electronic Address"), help: Some("Electronic address for French e-invoicing platforms (PDP/PPF)."), countries: Countries::List(FR_AND_OVERSEAS_TERRITORIES));
    add!("FR_SIREN", sequence: Some(20), scheme: Some("0002"), label: Some("SIREN"), help: Some("French 9-digit business identification number."), placeholder: Some("552008443"), display_optional: Some("show"), category: Some("EN"), validation_function: Some(stdnum_fr_siren_validate), countries: Countries::List(FR_AND_OVERSEAS_TERRITORIES));
    add!("FR_SIRET", sequence: Some(10), scheme: Some("0009"), label: Some("SIRET"), help: Some("French 14-digit establishment identification number (SIREN + NIC)."), placeholder: Some("33417522101010"), display_optional: Some("show"), category: Some("EN"), validation_function: Some(stdnum_fr_siret_validate), countries: Countries::List(FR_AND_OVERSEAS_TERRITORIES));
    add!("HK_BRN", label: Some("BRN"), help: Some("Business Registration Number."), placeholder: Some("12345678"), category: Some("EN"), countries: Countries::List(&["HK"]));
    add!("HR_EN", sequence: Some(10), label: Some("Company ID"), help: Some("Croatian company ID number."), placeholder: Some("33392005961"), category: Some("EN"), validation_function: Some(hr_en_validate), countries: Countries::List(&["HR"]));
    add!("HU_EN", sequence: Some(30), label: Some("Company ID"), help: Some("Hungarian company ID number."), placeholder: Some("80-71-592153"), category: Some("EN"), countries: Countries::List(&["HU"]));
    // The "EU" prefixed VAT (ANUM), deduced from HU_TIN
    add!("HU_VAT", sequence: Some(10), scheme: Some("9910"), placeholder: Some("HU12345676"), category: Some("VAT"), countries: Countries::List(&["HU"]));
    add!("ID_TKU", sequence: Some(12), label: Some("TKU"), help: Some("Branch Number of your company, leave empty for headquarters."), placeholder: Some("000000"), category: Some("EN"), countries: Countries::List(&["ID"]), synced: Some(false));
    add!("IE_PPSN", label: Some("PPSN"), help: Some("Ireland Personal Public Service Number."), placeholder: Some("6433435OA"), category: Some("CN"), validation_function: Some(stdnum_ie_ppsn_validate), countries: Countries::List(&["IE"]));
    // Note: 'IT_CODICE' skipped for now, will need a refactor in itself.
    add!("IT_CUC", label: Some("CUC"), help: Some("CBI CUC code (Codice Univoco CBI) used for electronic banking."), placeholder: Some("A1B2C3D4"), display_optional: Some("hide"), validation_function: Some(it_cuc_validate), countries: Countries::List(&["IT"]));
    add!("JP_EN", sequence: Some(10), scheme: Some("0188"), label: Some("SST"), help: Some("Japanese corporate number (Specified Subject to Tax)."), placeholder: Some("7000012050002"), category: Some("EN"), validation_function: Some(stdnum_jp_en_validate), countries: Countries::List(&["JP"]));
    add!("KE_EN", label: Some("Company ID"), category: Some("EN"), countries: Countries::List(&["KE"]));
    add!("LEI", sequence: Some(100), scheme: Some("0199"), label: Some("LEI"), help: Some("Legal Entity Identifier"), placeholder: Some("213800KUD8LAJWSQ9D15"), validation_function: Some(stdnum_lei_validate), countries: Countries::List(SEPA_COUNTRIES));
    add!("LT_JAK", sequence: Some(10), scheme: Some("0200"), label: Some("Company ID"), help: Some("Lithuanian legal entity code (JAK)."), category: Some("EN"), countries: Countries::List(&["LT"]));
    // RCS
    add!("LU_EN", sequence: Some(10), label: Some("Company ID"), help: Some("Luxembourg business registry number."), placeholder: Some("B123456"), category: Some("EN"), countries: Countries::List(&["LU"]));
    add!("LU_MAT", sequence: Some(200), scheme: Some("0240"), label: Some("Luxembourg Register of legal persons"), help: Some("Luxembourg TIN-like numbers for non-natural persons."), placeholder: Some("12345678911"), category: Some("EN"), countries: Countries::List(&["LU"]));
    add!("LV_EN", sequence: Some(10), scheme: Some("0218"), label: Some("Company ID"), help: Some("Latvian unified registration number."), placeholder: Some("40003521600"), category: Some("EN"), validation_function: Some(stdnum_lv_en_validate), countries: Countries::List(&["LV"]));
    add!("MA_ICE", sequence: Some(10), label: Some("ICE"), help: Some("Moroccan joint business identifier (Identifiant Commun de l'Entreprise)."), placeholder: Some("001561191000066"), category: Some("EN"), validation_function: Some(stdnum_ma_ice_validate), countries: Countries::List(&["MA"]));
    add!("MU_BRN", sequence: Some(10), label: Some("BRN"), help: Some("Mauritian Business Registration Number."), category: Some("EN"), countries: Countries::List(&["MU"]));
    add!("MY_EN", sequence: Some(10), scheme: Some("0230"), label: Some("Company ID"), help: Some("Malaysian company registration number."), category: Some("EN"), countries: Countries::List(&["MY"]));
    add!("NG_EN", label: Some("Company ID"), placeholder: Some("RC123456"), category: Some("EN"), countries: Countries::List(&["NG"]));
    add!("NL_KVK", sequence: Some(10), scheme: Some("0106"), help: Some("Dutch Chamber of Commerce registration number."), label: Some("KVK"), placeholder: Some("12345678"), category: Some("EN"), validation_function: Some(nl_kvk_validate), countries: Countries::List(&["NL"]));
    add!("NL_OB", sequence: Some(30), help: Some("OB-number cannot be computed from the VAT for sole proprietorships."), label: Some("OB"), placeholder: Some("123456782B90"), category: Some("VAT"), countries: Countries::List(&["NL"]));
    add!("NL_OIN", sequence: Some(20), scheme: Some("0190"), help: Some("Dutch government Organisation Identification Number."), label: Some("OIN"), placeholder: Some("00000003123456780000"), category: Some("EN"), validation_function: Some(nl_oin_validate), countries: Countries::List(&["NL"]));
    add!("NO_EN", sequence: Some(10), scheme: Some("0192"), label: Some("BrÃ¸nnÃ¸ysund nr"), help: Some("Norwegian Register of Legal Entities (BrÃ¸nnÃ¸ysund Register Center)"), placeholder: Some("974 760 673"), category: Some("EN"), validation_function: Some(stdnum_no_en_validate), countries: Countries::List(&["NO"]));
    add!("NZ_EN", placeholder: gln_shared_vals().placeholder, validation_function: gln_shared_vals().validation_function, sequence: Some(10), scheme: Some("0088"), label: Some("NZBN"), help: Some("New Zealand Business Number."), category: Some("EN"), countries: Countries::List(&["NZ"]));
    // CUI <-> RUT : to_ruc/to_dni
    add!("PE_CUI", sequence: Some(10), label: Some("Company ID"), help: Some("Peruvian unique taxpayer registry number (RUC)."), placeholder: Some("101174102"), countries: Countries::List(&["PE"]));
    add!("PK_CN", label: Some("Consumer Identification"), help: Some("Pakistani Computerized National Identity Card number (CNIC), 13 digits."), placeholder: Some("12345-1234567-8"), category: Some("CN"), validation_function: Some(pk_cn_validate), countries: Countries::List(&["PK"]));
    add!("PT_EN", label: Some("Company ID"), placeholder: Some("123456"), category: Some("EN"), countries: Countries::List(&["PT"]));
    // Same as VAT without country prefix. Also called CUI or CIF.
    add!("RO_EN", label: Some("Company ID"), placeholder: Some("1234567897"), category: Some("EN"), validation_function: Some(stdnum_ro_cui_validate), countries: Countries::List(&["RO"]));
    add!("RS_EN", label: Some("Company ID"), category: Some("EN"), countries: Countries::List(&["RS"]));
    add!("SE_EN", sequence: Some(10), scheme: Some("0007"), label: Some("Company ID"), help: Some("Swedish organization number (Organisationsnummer)."), placeholder: Some("1234567897"), category: Some("EN"), validation_function: Some(stdnum_se_en_validate), format_function: Some(stdnum_se_en_format), countries: Countries::List(&["SE"]));
    add!("SG_UEN", sequence: Some(10), scheme: Some("0195"), label: Some("UEN"), help: Some("Singapore Unique Entity Number."), placeholder: Some("00192200M"), category: Some("EN"), validation_function: Some(sg_uen_validate), countries: Countries::List(&["SG"]));
    add!("SI_EN", sequence: Some(10), label: Some("Company ID"), help: Some("Slovenian business registration number (matiÄna Å¡tevilka)."), category: Some("EN"), validation_function: Some(stdnum_si_en_validate), countries: Countries::List(&["SI"]));
    add!("SK_EN", sequence: Some(10), label: Some("Company ID"), help: Some("Slovak company identification number (IÄŒO)."), category: Some("EN"), countries: Countries::List(&["SK"]));
    add!("SK_TIN", sequence: Some(20), scheme: Some("0245"), label: Some("DIÄŒ"), help: Some("Slovak tax identification number (DIÄŒ)."), category: Some("TIN"), countries: Countries::List(&["SK"]));
    add!("TH_BRANCH_CODE", sequence: Some(20), label: Some("Branch Code"), help: Some("The 5-digit branch code as registered with the Revenue Department. Leave empty for Head Office."), placeholder: Some("00000"), category: Some("EN"), validation_function: Some(th_branch_code_validate), countries: Countries::List(&["TH"]));
    add!("TR_EN", label: Some("Company ID"), category: Some("EN"), countries: Countries::List(&["TR"]));
    add!("TR_MERSIS", label: Some("Mersis Number"), countries: Countries::List(&["TR"]));
    add!("TR_TICARET_SICIL", label: Some("Trade Registry Number"), countries: Countries::List(&["TR"]));
    add!("TR_SUBE", label: Some("Branch Number"), countries: Countries::List(&["TR"]));
    add!("UZ_EN", sequence: Some(20), label: Some("VAT Registry (VAT ID)"), placeholder: Some("402118559023"), category: Some("EN"), countries: Countries::List(&["UZ"]));
    add!("PASSPORT", label: Some("Passport"), help: Some("Passport number."), category: Some("CN"), countries: Countries::List(&["AR", "PE", "CO", "UY", "EC"]));
    // Keep international identifiers at the end of the dict
    add!("DUNS", sequence: Some(100), scheme: Some("0060"), label: Some("DUNS"), help: Some("Dun & Bradstreet unique 9-digit business identifier."), placeholder: Some("372441183"), countries: Countries::None);
    add!("EAN_GLN", placeholder: gln_shared_vals().placeholder, validation_function: gln_shared_vals().validation_function, sequence: Some(200), scheme: Some("0088"), label: Some("EAN/GLN"), display_optional: Some("hide"), help: Some("Global Location Number, used to identify parties and locations."), countries: Countries::None, synced: Some(false));
    // default non-structured identifier
    add!("OTHER", sequence: Some(1000), label: Some("Company ID"), category: Some("EN"), help: Some("Company identification number"), countries: Countries::None);
    m
});

/// `stdnum.si.maticna.validate` â€” no Rust equivalent yet.
fn stdnum_si_en_validate(_value: &str) -> ValidatorResult {
    todo!("TODO(port): partner_identifiers.py:925 stdnum SI maticna validation has no Rust equivalent yet")
}

/// `ALL_IDENTIFIERS_METADATA = {**TIN_METADATA, **ADDITIONAL_IDENTIFIERS_METADATA}`.
pub static ALL_IDENTIFIERS_METADATA: Lazy<IndexMap<&'static str, IdentifierMetadata>> = Lazy::new(|| {
    TIN_METADATA
        .iter()
        .chain(ADDITIONAL_IDENTIFIERS_METADATA.iter())
        .map(|(key, metadata)| (*key, metadata.clone()))
        .collect()
});

/// Should most likely not be used directly.
/// Use `res.partner._get_all_identifiers_metadata()` instead.
///
/// First TIN metadata mapped to `country_code`; we assume one tax ID per
/// country. Python returns `{'key': key, **metadata}` or `{}`; here
/// `Option<(key, metadata)>`.
pub fn get_tin_metadata_of_country(country_code: &str) -> Option<(&'static str, &'static IdentifierMetadata)> {
    for (key, metadata) in TIN_METADATA.iter() {
        if metadata.countries.codes().contains(&country_code) {
            return Some((key, metadata));
        }
    }
    None
}

/// Identifiers derivable from `(key, value)` identifier.
/// Example: FR_SIRET => FR_SIREN, BE_VAT => BE_EN.
pub fn get_deduced_identifiers(key: &str, value: &str) -> IndexMap<&'static str, String> {
    let mut deduced = IndexMap::new();
    if key == "AE_TRN" {
        let digits = strip_non_digits(value);
        // value[:10] â€” characters
        deduced.insert("AE_TIN", digits.chars().take(10).collect());
    }
    if key == "AU_ACN" && stdnum_au_acn_is_valid(value) {
        deduced.insert("AU_ABN", stdnum_au_acn_to_abn(value));
    }
    if key == "BE_VAT" {
        deduced.insert("BE_EN", get_non_prefixed_identifier("BE", value));
    }
    if key == "DK_VAT" {
        deduced.insert("DK_CVR", get_non_prefixed_identifier("DK", value));
    }
    if key == "FR_SIRET" {
        deduced.insert("FR_SIREN", stdnum_fr_siret_to_siren(value));
    }
    if key == "HU_TIN" {
        // get_prefixed_identifier('HU', value)[:10] â€” "HU" + 8 digits
        let prefixed = get_prefixed_identifier("HU", value);
        deduced.insert("HU_VAT", prefixed.chars().take(10).collect());
    }
    if key == "SG_GST" {
        deduced.insert("SG_UEN", value.to_string());
    }
    if key == "SK_VAT" {
        deduced.insert("SK_TIN", get_non_prefixed_identifier("SK", value));
    }
    if key == "RO_VAT" {
        deduced.insert("RO_EN", get_non_prefixed_identifier("RO", value));
    }
    if key == "FI_VAT" {
        // FI + Y-tunnus (8 digits)
        deduced.insert("FI_EN", get_non_prefixed_identifier("FI", value));
    }
    if key == "NO_VAT" {
        // NO + organisation number (9 digits) + optional 'MVA'
        let non_prefixed = get_non_prefixed_identifier("NO", value);
        deduced.insert("NO_EN", non_prefixed.chars().take(9).collect());
    }
    if key == "SE_VAT" {
        // SE + organisation number (10 digits) + '01'
        let non_prefixed = get_non_prefixed_identifier("SE", value);
        deduced.insert("SE_EN", non_prefixed.chars().take(10).collect());
    }
    deduced
}

/// Add the country prefix.
/// Example: "0477472701" => "BE0477472701".
pub fn get_prefixed_identifier(country_code: &str, value: &str) -> String {
    if value.starts_with(country_code) {
        return value.to_string(); // keep idempotent
    }
    format!("{country_code}{value}")
}

/// Strip the country prefix from identifier.
pub fn get_non_prefixed_identifier(country_code: &str, value: &str) -> String {
    if !value.starts_with(country_code) {
        return value.to_string(); // keep idempotent
    }
    value[country_code.len()..].to_string()
}

/// True for the user-entered placeholders that mean "no value"
/// (e.g. "/", "N/A").
pub fn is_identifier_void(identifier: &str) -> bool {
    if identifier.is_empty() {
        return true;
    }
    matches!(identifier, "/" | "na" | "NA" | "N/A" | "not applicable")
}

/// Very basic normalization of identifier, handle the "no value"/void
/// placeholders. Python returns `None` for void values.
pub fn normalize_identifier(value: &str) -> Option<String> {
    if is_identifier_void(value) {
        None
    } else {
        Some(value.trim().to_string())
    }
}

/// Return error message to use everywhere a malformed identifier
/// is rejected.
///
/// The Python signature takes `env` and translates through `env._(...)`; the
/// `env` parameter is dropped here (the English message is kept, per
/// docs/PORTING_GUIDE.md) and `identifier_label` is assumed to be an
/// already-translated label (the Python `isinstance(LazyGettext)` check is
/// therefore not needed).
pub fn validation_error_message(identifier_label: &str, identifier_value: &str, example: Option<&str>) -> String {
    let example = match example {
        Some(example) => format!("\nExample: {example}"),
        None => String::new(),
    };
    let identifier_label = if identifier_label.is_empty() {
        String::new()
    } else {
        format!(" ({identifier_label})")
    };
    format!("Invalid identifier: {identifier_value}{identifier_label}.{example}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_metadata_tables() {
        // spot checks on the transcribed tables
        assert_eq!(TIN_METADATA.len(), 73);
        assert_eq!(ADDITIONAL_IDENTIFIERS_METADATA.len(), 63);
        assert_eq!(
            ALL_IDENTIFIERS_METADATA.len(),
            TIN_METADATA.len() + ADDITIONAL_IDENTIFIERS_METADATA.len()
        );
        let be_vat = &TIN_METADATA["BE_VAT"];
        assert_eq!(be_vat.scheme, Some("9925"));
        assert_eq!(be_vat.placeholder, Some("BE0477472701"));
        assert_eq!(be_vat.category, Some("VAT"));
        assert_eq!(be_vat.countries.codes(), &["BE"]);
        let fr_vat = &TIN_METADATA["FR_VAT"];
        assert_eq!(fr_vat.countries.codes().len(), FR_AND_OVERSEAS_TERRITORIES.len());
        assert!(fr_vat.countries.codes().contains(&"GF"));
        let lei = &ADDITIONAL_IDENTIFIERS_METADATA["LEI"];
        assert_eq!(lei.countries.codes().len(), SEPA_COUNTRIES.len());
        let other = &ADDITIONAL_IDENTIFIERS_METADATA["OTHER"];
        assert_eq!(other.countries, Countries::None);
        let ae_tin = &ADDITIONAL_IDENTIFIERS_METADATA["AE_TIN"];
        assert!(ae_tin.validation_function.is_some());
        let categories: Vec<&str> = TIN_METADATA.values().filter_map(|m| m.category).collect();
        assert!(categories.iter().all(|c| COMPANY_CATEGORIES.contains(c)));
    }

    #[test]
    fn test_get_tin_metadata_of_country() {
        let (key, metadata) = get_tin_metadata_of_country("BE").unwrap();
        assert_eq!(key, "BE_VAT");
        assert_eq!(metadata.scheme, Some("9925"));
        assert!(get_tin_metadata_of_country("ZZ").is_none());
        assert!(get_tin_metadata_of_country("").is_none());
    }

    #[test]
    fn test_prefixed_identifiers() {
        assert_eq!(get_prefixed_identifier("BE", "0477472701"), "BE0477472701");
        assert_eq!(get_prefixed_identifier("BE", "BE0477472701"), "BE0477472701"); // idempotent
        assert_eq!(get_non_prefixed_identifier("BE", "BE0477472701"), "0477472701");
        assert_eq!(get_non_prefixed_identifier("BE", "0477472701"), "0477472701"); // idempotent
    }

    #[test]
    fn test_is_identifier_void() {
        for void in ["", "/", "na", "NA", "N/A", "not applicable"] {
            assert!(is_identifier_void(void), "{void}");
        }
        assert!(!is_identifier_void("BE0477472701"));
        assert_eq!(normalize_identifier("  BE0477472701 "), Some("BE0477472701".to_string()));
        assert_eq!(normalize_identifier("/"), None);
        assert_eq!(normalize_identifier("N/A"), None);
    }

    #[test]
    fn test_get_deduced_identifiers_local_branches() {
        let mut deduced = get_deduced_identifiers("BE_VAT", "BE0477472701");
        assert_eq!(deduced.shift_remove("BE_EN").unwrap(), "0477472701");

        let mut deduced = get_deduced_identifiers("HU_TIN", "12345678-1-11");
        assert_eq!(deduced.shift_remove("HU_VAT").unwrap(), "HU12345678");

        let mut deduced = get_deduced_identifiers("SG_GST", "00192200M");
        assert_eq!(deduced.shift_remove("SG_UEN").unwrap(), "00192200M");

        let mut deduced = get_deduced_identifiers("AE_TRN", "100.123.4567XXX");
        assert_eq!(deduced.shift_remove("AE_TIN").unwrap(), "1001234567");

        let mut deduced = get_deduced_identifiers("SE_VAT", "SE123456789701");
        assert_eq!(deduced.shift_remove("SE_EN").unwrap(), "1234567897");

        let mut deduced = get_deduced_identifiers("NO_VAT", "NO974760673MVA");
        assert_eq!(deduced.shift_remove("NO_EN").unwrap(), "974760673");

        // no deductions for an unknown key
        assert!(get_deduced_identifiers("US_TIN", "123-45-6789").is_empty());
    }

    #[test]
    fn test_validation_error_message() {
        assert_eq!(
            validation_error_message("VAT", "BE0477", None),
            "Invalid identifier: BE0477 (VAT)."
        );
        assert_eq!(
            validation_error_message("VAT", "BE0477", Some("BE0477472701")),
            "Invalid identifier: BE0477 (VAT).\nExample: BE0477472701"
        );
        assert_eq!(
            validation_error_message("", "BE0477", None),
            "Invalid identifier: BE0477."
        );
    }
}
