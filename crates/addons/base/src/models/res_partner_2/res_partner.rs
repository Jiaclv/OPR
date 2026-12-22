//! Port of `odoo/addons/base/models/res_partner.py` lines 1400-2492 -- the
//! second part of `ResPartner` (the partner-identifier machinery, VAT checks
//! framework and address helpers) and `ResPartnerIndustry`.
//! (unit base-res-partner-2)
//!
//! The definition of `res.partner` (fields + the methods whose `def` is
//! before line 1400) is ported by unit base-res-partner in
//! `models/res_partner.rs`; `ResPartner2` below is a pure `_inherit`
//! extension registering only the methods of this range. The per-country
//! `check_vat_*` / `format_vat_*` helpers live in the sibling module
//! `res_partner_vat`.

use std::cmp::Ordering;
use std::sync::LazyLock;

use odoo::logging::Logger;
use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::prelude::*;
use odoo_tools::partner_identifiers as pi;
use regex::Regex;

/// `_logger = logging.getLogger(__name__)`.
fn logger() -> Logger {
    Logger::new("odoo.addons.base.models.res_partner")
}

// -------------------------------------------------------------------------
// Module constants of `res_partner.py` (lines 46-128, shared by both units;
// defined here for the methods of this range)
// -------------------------------------------------------------------------

/// `EU_EXTRA_VAT_CODES_INV` (res_partner.py:53): the inverse of
/// `EU_EXTRA_VAT_CODES = {'GR': 'EL', 'GB': 'XI'}`.
pub(crate) fn eu_extra_vat_codes_inv(prefix: &str) -> Option<&'static str> {
    match prefix {
        "EL" => Some("GR"),
        "XI" => Some("GB"),
        _ => None,
    }
}

/// `EU_VAT_UNPREFIXED` (res_partner.py:59): countries where a national tax ID
/// is also accepted in the VAT field and is not valid with a country prefix,
/// so we don't add one.
pub(crate) const EU_VAT_UNPREFIXED: [&str; 3] = ["RO", "HU", "DE"];

/// `PK_VAT` (res_partner.py:55).
pub(crate) static PK_VAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[a-zA-Z\d]{7,8}|\d{13}").unwrap());

/// `_ref_vat` (res_partner.py:62): one example VAT number per country code.
/// The `LazyTranslate` entries are kept as their English source text.
pub(crate) fn ref_vat(country_code: &str) -> Option<&'static str> {
    match country_code {
        "al" => Some("ALJ91402501L"),
        "ar" => Some("20055361682"),
        "at" => Some("ATU12345675"),
        "au" => Some("83 914 571 673"),
        "be" => Some("BE0477472701"),
        "bg" => Some("BG1234567892"),
        "br" => Some("either 11 digits for CPF or 14 characters for CNPJ"),
        "ca" => Some("123456782 or 123456782RT0001"),
        "cr" => Some("3101012009"),
        "ch" => Some("CHE-123.456.788 TVA or CHE-123.456.788 MWST or CHE-123.456.788 IVA"),
        "cl" => Some("76086428-5"),
        "co" => Some("213123432-1"),
        "cy" => Some("CY10259033P"),
        "cz" => Some("CZ12345679"),
        "de" => Some("DE123456788 or 12/345/67890"),
        "dk" => Some("DK12345674"),
        "do" => Some("1-01-85004-3 or 101850043"),
        "ec" => Some("1792060346001 or 1792060346"),
        "ee" => Some("EE123456780"),
        "es" => Some("ESA12345674"),
        "fi" => Some("FI12345671"),
        "fr" => Some("FR23334175221"),
        "gb" => Some("GB123456782 or XI123456782"),
        "gr" => Some("EL123456783"),
        "hu" => Some("HU12345676 or 12345678-1-11 or 8071592153"),
        "hr" => Some("HR01234567896"),
        "id" => Some("1234567890123456"),
        "ie" => Some("IE1234567FA"),
        "il" => Some("XXXXXXXXX [9 digits] and it should respect the Luhn algorithm checksum"),
        "in" => Some("12AAAAA1234AAZA"),
        "is" => Some("IS062199"),
        "it" => Some("IT12345670017"),
        "jp" => Some("T7000012050002"),
        "kr" => Some("123-45-67890 or 1234567890"),
        "lt" => Some("LT123456715"),
        "lu" => Some("LU12345613"),
        "lv" => Some("LV41234567891"),
        "ma" => Some("12345678"),
        "mc" => Some("FR53000004605"),
        "me" => Some("ME02655284"),
        "mt" => Some("MT12345634"),
        "mx" => Some("GODE561231GR8"),
        "nl" => Some("NL123456782B90"),
        "no" => Some("NO123456785"),
        "nz" => Some("49-098-576 or 49098576"),
        "pe" => Some("10XXXXXXXXY or 20XXXXXXXXY or 15XXXXXXXXY or 16XXXXXXXXY or 17XXXXXXXXY"),
        "ph" => Some("123-456-789-123"),
        "pk" => Some("1234567 or B594380 or 1234567-8 or 12345-1234567-8"),
        "pl" => Some("PL1234567883"),
        "pt" => Some("PT123456789"),
        "ro" => Some("RO1234567897 or 8001011234567 or 9000123456789"),
        "rs" => Some("RS101134702"),
        "ru" => Some("123456789047"),
        "se" => Some("SE123456789701"),
        "si" => Some("SI12345679"),
        "sk" => Some("SK2022749619"),
        "sm" => Some("SM24165"),
        "th" => Some("0123456789016 or 1234545678781 [13 digits]"),
        "tr" => Some("11111111111 (NIN) or 2222222222 (VKN)"),
        "ua" => Some("12345678 or UA12345678 (EDRPOU), 1234567890 (RNOPP) or 123456789012 (IPN)"),
        "uy" => Some("Example: '219999830019' (format: 12 digits, all numbers, valid check digit)"),
        "uz" => Some("123456789 (TIN) or 12345678901234 (PINFL)"),
        "ve" => Some("V-12345678-1, V123456781, V-12.345.678-1"),
        "xi" => Some("XI123456782"),
        "sa" => Some("310175397400003 [Fifteen digits, first and last digits should be \"3\"]"),
        _ => None,
    }
}

/// `eu_vat.MEMBER_STATES` (python-stdnum `stdnum.eu.vat`): the EU member
/// state codes, lowercase.
pub(crate) const EU_VAT_MEMBER_STATES: [&str; 27] = [
    "at", "be", "bg", "cy", "cz", "de", "dk", "ee", "es", "fi", "fr", "gr", "hr", "hu", "ie", "it",
    "lt", "lu", "lv", "mt", "nl", "pl", "pt", "ro", "se", "si", "sk",
];

// -------------------------------------------------------------------------
// Small shared helpers
// -------------------------------------------------------------------------

/// The ids of a recordset as the `Value` a dynamic `call` carries (a
/// recordset cannot travel through `call`, contract §13). An empty recordset
/// gives `False`, like a falsy Python recordset.
pub(crate) fn rec_ids_value(recs: &Records) -> OdooResult<Value> {
    let mut ids = Vec::with_capacity(recs.len());
    for id in recs.ids() {
        match id.as_i64() {
            Some(id) => ids.push(Value::Int(id)),
            None => {
                return Err(OdooError::internal(
                    "cannot pass a not-yet-saved recordset through a dynamic call",
                ));
            }
        }
    }
    if ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::from_vec(ids))
}

/// The recordset a `country` argument of a dynamic call stands for: an id, a
/// list of ids, or a falsy value (`False` / `None`).
pub(crate) fn browse_country(recs: &Records, value: &Value) -> Records {
    let mut ids: Vec<odoo_orm::identifiers::Id> = Vec::new();
    match value {
        Value::Int(id) => ids.push(odoo_orm::identifiers::Id::Db(*id)),
        items @ (Value::Array(_) | Value::Tuple(_)) => {
            if let Some(items) = items.as_slice() {
                ids.extend(items.iter().filter_map(|v| v.as_i64().map(odoo_orm::identifiers::Id::Db)));
            }
        }
        _ => {}
    }
    recs.model("res.country").browse(ids)
}

/// `stdnum.util.clean(value, deletechars)` (python-stdnum): remove the given
/// characters from the value and strip the surrounding spaces.
pub(crate) fn util_clean(value: &str, deletechars: &str) -> String {
    value.chars().filter(|c| !deletechars.contains(*c)).collect::<String>().trim().to_string()
}

/// The `Value` a dynamic call returned (contract §13): a `Ret::Records`
/// result is represented by its ids.
pub(crate) async fn call_value(
    recs: &Records,
    method: &str,
    args: &[Value],
    kwargs: &Object,
) -> OdooResult<Value> {
    match recs.call(method, args, kwargs).await? {
        odoo_orm::method::Ret::Value(value) => Ok(value),
        odoo_orm::method::Ret::None => Ok(Value::Null),
        odoo_orm::method::Ret::Records(records) => rec_ids_value(&records),
    }
}

/// The `(vat, country_code)` tuple `self._run_vat_checks(...)` returns,
/// destructured from a dynamic call (an async fn cannot recurse on itself,
/// so the recursion goes through the method chain).
pub(crate) async fn run_vat_checks(
    recs: &Records,
    country: &Value,
    vat: &Value,
    partner_name: &Value,
    validation: &Value,
) -> OdooResult<(Value, Value)> {
    let result = call_value(
        recs,
        "_run_vat_checks",
        &[country.clone(), vat.clone()],
        &vals! {
            "partner_name": partner_name.clone(),
            "validation": validation.clone(),
        },
    )
    .await?;
    let Some(items) = result.as_slice() else {
        return Err(OdooError::internal(
            "_run_vat_checks did not return a (vat, country_code) tuple",
        ));
    };
    Ok((
        items.first().cloned().unwrap_or(Value::Null),
        items.get(1).cloned().unwrap_or(Value::Null),
    ))
}

/// `metadata.get('examples') or metadata.get('placeholder')` on a metadata
/// dict as a `Value`.
fn metadata_example(metadata: &Value) -> Value {
    match metadata.get("examples") {
        Some(examples) if examples.is_truthy() => examples.clone(),
        _ => metadata
            .get("placeholder")
            .cloned()
            .filter(|value| value.is_truthy())
            .unwrap_or(Value::Null),
    }
}

/// One entry of `TIN_METADATA` / `ADDITIONAL_IDENTIFIERS_METADATA` as the
/// `dict` the Python code sees. The callable entries
/// (`validation_function`, `format`) cannot travel in a `Value` and are
/// always `None` here; the helpers that call them read the struct tables
/// ([`base_identifier_metadata`]) instead.
fn identifier_metadata_to_value(metadata: &pi::IdentifierMetadata) -> Value {
    Value::Object({
        let mut entry = Object::new();
        entry.insert(
            "sequence".into(),
            metadata.sequence.map(|s| Value::Int(s as i64)).unwrap_or(Value::Null),
        );
        entry.insert(
            "scheme".into(),
            metadata.scheme.map(Value::from).unwrap_or(Value::Null),
        );
        entry.insert("label".into(), metadata.label.map(Value::from).unwrap_or(Value::Null));
        entry.insert("help".into(), metadata.help.map(Value::from).unwrap_or(Value::Null));
        entry.insert(
            "placeholder".into(),
            metadata.placeholder.map(Value::from).unwrap_or(Value::Null),
        );
        entry.insert("examples".into(), Value::from_vec(metadata.examples.iter().copied()));
        entry.insert(
            "category".into(),
            metadata.category.map(Value::from).unwrap_or(Value::Null),
        );
        entry.insert(
            "countries".into(),
            match &metadata.countries {
                pi::Countries::None => Value::Bool(false),
                pi::Countries::List(codes) => Value::from_vec(codes.iter().copied()),
            },
        );
        entry.insert("validation_function".into(), Value::Null);
        entry.insert("format".into(), Value::Null);
        entry.insert(
            "display_optional".into(),
            metadata.display_optional.map(Value::from).unwrap_or(Value::Null),
        );
        entry.insert(
            "synced".into(),
            metadata.synced.map(Value::from).unwrap_or(Value::Null),
        );
        entry
    })
}

/// The `IdentifierMetadata` of a key in the base metadata tables -- the struct
/// view used for the callable fields, which a `Value` cannot carry. Entries
/// added by an override of `_get_all_additional_identifiers_metadata` are not
/// visible here (see the unit status file).
fn base_identifier_metadata(key: &str) -> Option<&'static pi::IdentifierMetadata> {
    pi::TIN_METADATA
        .get(key)
        .or_else(|| pi::ADDITIONAL_IDENTIFIERS_METADATA.get(key))
}

/// `eu_vat.validate` (python-stdnum `stdnum.eu.vat`) -- no Rust equivalent yet.
fn eu_vat_validate(_value: &str) -> Result<String, pi::IdentifierValidationError> {
    todo!("TODO(port): res_partner.py:1634 uses eu_vat.validate (third-party library python-stdnum)")
}

// -------------------------------------------------------------------------
// ResPartner (part 2): the pure extension
// -------------------------------------------------------------------------

/// `class ResPartner(models.Model)` -- the part ported by this unit
/// (`res_partner.py` lines 1400-2479). A pure `_inherit` extension: the
/// model definition (fields and the earlier methods) is registered by unit
/// base-res-partner in `models/res_partner.rs`.
pub struct ResPartner2;

impl ModelDef for ResPartner2 {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.partner"])
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = identifier_methods();
        methods.extend(super::res_partner_vat::vat_methods());
        methods
    }
}

/// The methods of `res_partner.py` L1400-1935, in the order of the file.
fn identifier_methods() -> Vec<Method> {
    vec![
        Method::new("_get_all_addr", _get_all_addr),
        Method::new("_get_res_city_by_name", _get_res_city_by_name).model(),
        Method::new("_check_additional_identifiers", _check_additional_identifiers)
            .constrains(&["additional_identifiers"]),
        Method::new("_onchange_vat", _onchange_vat).onchange(&["vat", "country_id"]),
        Method::new("_inverse_vat", _inverse_vat),
        Method::new("_check_vat", _check_vat),
        Method::new("_run_vat_checks", _run_vat_checks).model(),
        Method::new("_check_vat_number", _check_vat_number).model(),
        Method::new("_build_vat_error_message", _build_vat_error_message).model(),
        Method::new("_get_country_specific_vat_variants", _get_country_specific_vat_variants).model(),
        Method::new("_get_vat_validation_method", _get_vat_validation_method).model(),
        Method::new("_format_vat_number", _format_vat_number).model(),
        Method::new("_validate_identifier", _validate_identifier).model(),
        Method::new("_validate_identifier_by_scheme", _validate_identifier_by_scheme).model(),
        Method::new("_format_identifier", _format_identifier).model(),
        Method::new("_pick_preferred_identifier", _pick_preferred_identifier).model(),
        Method::new(
            "_compute_available_additional_identifiers_metadata",
            _compute_available_additional_identifiers_metadata,
        )
        .depends_context(&["company"])
        .depends(&["country_id", "additional_identifiers"]),
        Method::new(
            "_lazy_translate_additional_identifiers_metadata",
            _lazy_translate_additional_identifiers_metadata,
        ),
        Method::new("_get_additional_identifier", _get_additional_identifier),
        Method::new("_set_additional_identifier", _set_additional_identifier),
        Method::new("_get_all_identifiers", _get_all_identifiers),
        Method::new("_get_all_identifiers_metadata", _get_all_identifiers_metadata).model(),
        Method::new("_get_allowed_identifier_metadata_keys", _get_allowed_identifier_metadata_keys)
            .model(),
        Method::new("_get_all_identifiers_metadata_by_scheme", _get_all_identifiers_metadata_by_scheme)
            .model(),
        Method::new("_get_all_additional_identifiers_metadata", _get_all_additional_identifiers_metadata)
            .model(),
        Method::new("_get_legal_entity_category_priority", _get_legal_entity_category_priority).model(),
        Method::new("_get_tax_category_priority", _get_tax_category_priority).model(),
        Method::new("_get_identifier_label", _get_identifier_label).model(),
        Method::new("_is_individual_identifier", _is_individual_identifier).model(),
        Method::new("_is_company_identifier", _is_company_identifier).model(),
        Method::new("_is_geolocalized", _is_geolocalized),
        Method::new(
            "_get_preferred_legal_entity_identifier_vals",
            _get_preferred_legal_entity_identifier_vals,
        ),
        Method::new("_get_preferred_tax_identifier_vals", _get_preferred_tax_identifier_vals),
        Method::new("_deduce_additional_identifiers_from_vat", _deduce_additional_identifiers_from_vat),
        Method::new("_clean_additional_identifiers", _clean_additional_identifiers),
        Method::new("_deduce_country_code", _deduce_country_code),
        Method::new("_get_identifier_fields", _get_identifier_fields).model(),
    ]
}

method! {
    /// `_get_all_addr(self)` (res_partner.py:1400): the postal addresses of
    /// the partner, in the shape the ISO20022 exports expect.
    async fn _get_all_addr(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // Python reads `self.state_id.code`: on an empty recordset this is
        // `False` (the port refuses `get` on an empty recordset).
        async fn related_code(recs: &Records, field: &str) -> OdooResult<Value> {
            let related = recs.recs(field).await?;
            if related.is_empty() {
                return Ok(Value::Bool(false));
            }
            related.get("code").await
        }
        let street = recs.get("street").await?;
        let street2 = recs.get("street2").await?;
        let zip = recs.get("zip").await?;
        let city = recs.get("city").await?;
        let state = related_code(recs, "state_id").await?;
        let country = related_code(recs, "country_id").await?;
        Ok(Ret::Value(v!([v!({
            "contact_type": street.clone(),
            "street": street,
            "street2": street2,
            "zip": zip,
            "city": city,
            "state": state,
            "country": country,
        })])))
    }
}

method! {
    /// `_get_res_city_by_name(self, name, country_id)` (res_partner.py:1413):
    /// find a `res.city` by name; the base model does not implement it.
    async fn _get_res_city_by_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _name: Value = p.get("name", Value::Null)?;
        let _country_id: Value = p.get("country_id", Value::Null)?;
        p.done()?;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_additional_identifiers(self)` (res_partner.py:1421): safety
    /// guard for paths that bypass `_clean_additional_identifiers`, so
    /// malformed values never reach the JSON.
    async fn _check_additional_identifiers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            // for key, value in (partner.additional_identifiers or {}).items()
            let stored = partner.get("additional_identifiers").await?;
            let Some(identifiers) = stored.as_object() else { continue };
            for (key, value) in identifiers {
                // `validation='error'` -- will raise ValidationError if invalid
                recs.model("res.partner")
                    .call(
                        "_validate_identifier",
                        &[Value::from(key.as_str()), value.clone(), v!("error")],
                        &Object::new(),
                    )
                    .await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_vat(self)` (res_partner.py:1430).
    async fn _onchange_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_check_vat", &[], &vals! {"validation": Value::Bool(false)}).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_vat(self)` (res_partner.py:1433): the inverse of the `vat`
    /// field.
    async fn _inverse_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_check_vat", &[], &Object::new()).await?;
        recs.call("_deduce_additional_identifiers_from_vat", &[], &Object::new()).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_check_vat(self, validation="error")` (res_partner.py:1437): run the
    /// VAT checks of every partner and store the formatted VAT back.
    async fn _check_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let validation: Value = p.get("validation", v!("error"))?;
        p.done()?;
        for partner in recs.iter() {
            let commercial = partner.recs("commercial_partner_id").await?;
            let country = commercial.get("country_id").await?;
            let vat = partner.get("vat").await?;
            let partner_name = partner.get("name").await?;
            let (new_vat, _country_code) = run_vat_checks(
                recs,
                &country,
                &vat,
                &partner_name,
                &validation,
            )
            .await?;
            if !new_vat.py_eq(&vat) {
                // To avoid unnecessary queries (perf tested)
                partner.set("vat", new_vat).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_run_vat_checks(self, country, vat, partner_name='', validation='error')`
    /// (res_partner.py:1445): checks a VAT number syntactically to ensure its
    /// validity upon saving.
    ///
    /// :param country: a country to check for
    /// :param vat: a string with the VAT number to check.
    /// :param partner_name: to put into the error message
    /// :param validation: if False, it will only return the formatted vat
    ///     without checking if it valid. if 'error', an incorrect number will
    ///     raise and if 'setnull' it will just return an empty vat
    ///
    /// :return: a two-elements tuple with: 1. the vat number; 2. the country
    ///     code of the country the VAT number was validated for, if it was
    ///     validated; `False` if it could not be validated against the
    ///     provided or guessed country.
    ///
    /// The ``country`` parameter travels through dynamic calls as ids (a
    /// recordset cannot, contract §13).
    async fn _run_vat_checks(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_value: Value = p.get("country", Value::Bool(false))?;
        let mut vat: String = p.get("vat", String::new())?;
        let partner_name: String = p.get("partner_name", String::new())?;
        let validation: Value = p.get("validation", v!("error"))?;
        p.done()?;
        let country = browse_country(recs, &country_value);

        if country.is_empty() || vat.is_empty() {
            return Ok(vat_check_result(Value::from(vat.as_str()), Value::Bool(false)));
        }
        if (1..=2).contains(&vat.chars().count()) {
            let new_partner = recs
                .model("res.partner")
                .new_record(vals! {"vat": Value::from(vat.as_str())}, None, None)
                .await?;
            let has_vat = new_partner.get("has_vat").await?;
            if !has_vat.is_truthy() || !validation.is_truthy() {
                return Ok(vat_check_result(Value::from(vat.as_str()), Value::Bool(false)));
            }
            if validation.as_str() == Some("setnull") {
                return Ok(vat_check_result(v!(""), Value::Bool(false)));
            }
            if validation.as_str() == Some("error") {
                return Err(OdooError::validation(
                    "To explicitly indicate no (valid) VAT, use '/', 'na' or 'NA' instead. ",
                ));
            }
        }

        let (vat_prefix, vat_number) = odoo_tools::business_data::split_vat(&vat, "");
        let original_vat = vat.clone();

        if vat_prefix == "EU" {
            let europe = recs
                .env()
                .ref_("base.europe", true)
                .await?
                .ok_or_else(|| OdooError::missing("No matching record found for external id 'base.europe'"))?;
            let europe_countries = europe.recs("country_ids").await?;
            if !europe_countries.contains(&country)? {
                // Foreign companies that trade with non-enterprises in the EU
                // may have a VATIN starting with "EU" instead of a country code.
                return Ok(vat_check_result(Value::from(original_vat.as_str()), Value::Bool(false)));
            }
        }

        let mut do_eu_check = false;
        let mut prefixed_country = String::new();
        let country_code = eu_extra_vat_codes_inv(&vat_prefix)
            .unwrap_or(vat_prefix.as_str())
            .to_string();
        let eu_prefix_group = recs
            .model("res.country.group")
            .search(&v!([v!(["code", "=", "EU_PREFIX"])]), 0, Some(1), None)
            .await?;
        let group_countries = if eu_prefix_group.is_empty() {
            None
        } else {
            Some(eu_prefix_group.recs("country_ids").await?)
        };
        let group_country_codes = match &group_countries {
            Some(countries) => countries.mapped("code").await?,
            None => Vec::new(),
        };
        let in_eu_prefix_group = group_country_codes
            .iter()
            .any(|code| code.as_str() == Some(country_code.as_str()));
        if in_eu_prefix_group {
            let country_group_codes = country.get("country_group_codes").await?;
            let has_eu_prefix_code = country_group_codes
                .as_slice()
                .map(|codes| codes.iter().any(|c| c.as_str() == Some("EU_PREFIX")))
                .unwrap_or(false);
            if has_eu_prefix_code && !vat_prefix.is_empty() {
                vat = vat_number.clone();
                prefixed_country = vat_prefix.clone();
            } else {
                do_eu_check = true;
            }
        }

        let country_code_value = country.get("code").await?;
        let code_to_check = if !prefixed_country.is_empty() {
            prefixed_country.clone()
        } else {
            country_code_value.as_str().unwrap_or_default().to_string()
        };
        // vat = self._format_vat_number(code_to_check, vat)
        let formatted = call_value(
            recs,
            "_format_vat_number",
            &[Value::from(code_to_check.as_str()), Value::from(vat.as_str())],
            &Object::new(),
        )
        .await?;
        let vat = formatted.as_str().unwrap_or_default().to_string();

        if prefixed_country == "GR" {
            prefixed_country = "EL".to_string();
        }

        let vat_to_return = format!("{prefixed_country}{vat}");

        // Avoid validating double prefix like BEBE0477472701
        let double_prefix = !prefixed_country.is_empty()
            && vat_to_return.starts_with(&format!("{prefixed_country}{prefixed_country}"));
        let checked = call_value(
            recs,
            "_check_vat_number",
            &[Value::from(code_to_check.as_str()), Value::from(vat.as_str())],
            &Object::new(),
        )
        .await?;
        let is_valid = checked.is_truthy() && !double_prefix;

        if !is_valid && prefixed_country.is_empty() {
            let company_country =
                browse_country(recs, &recs.env().company().await?.get("country_id").await?);
            if !company_country.is_empty() && company_country != country {
                let validation_method = call_value(
                    recs,
                    "_get_vat_validation_method",
                    &[company_country.get("code").await?],
                    &Object::new(),
                )
                .await?;
                if validation_method.is_truthy() {
                    let (cross_border_vat, cross_border_code) = run_vat_checks(
                        recs,
                        &rec_ids_value(&company_country)?,
                        &Value::from(original_vat.as_str()),
                        &Value::from(partner_name.as_str()),
                        &v!("setnull"),
                    )
                    .await?;
                    if cross_border_vat.is_truthy() {
                        return Ok(vat_check_result(cross_border_vat, cross_border_code));
                    }
                }
            }
        }

        // The context key 'no_vat_validation' allows you to store/set a VAT
        // number without doing validations. This is for API pushes from
        // external platforms where you have no control over VAT numbers.
        let no_vat_validation = recs
            .env()
            .context()
            .get("no_vat_validation")
            .map(Value::is_truthy)
            .unwrap_or(false);
        if !validation.is_truthy() || no_vat_validation {
            return Ok(vat_check_result(
                Value::from(vat_to_return.as_str()),
                Value::from(code_to_check.as_str()),
            ));
        }

        if !is_valid {
            let partner_label = if partner_name.is_empty() {
                "partner".to_string()
            } else {
                format!("partner [{partner_name}]")
            };
            let error_args = [
                Value::from(code_to_check.as_str()),
                Value::from(vat_to_return.as_str()),
                Value::from(partner_label.as_str()),
            ];
            if do_eu_check {
                let eu_country = recs
                    .model("res.country")
                    .search(&v!([v!(["code", "=", country_code.as_str()])]), 0, Some(1), None)
                    .await?;
                match run_vat_checks(
                    recs,
                    &rec_ids_value(&eu_country)?,
                    &Value::from(format!("{vat_prefix}{vat_number}")),
                    &Value::from(partner_name.as_str()),
                    &validation.clone(),
                )
                .await
                {
                    Ok((vat, country_code)) => return Ok(vat_check_result(vat, country_code)),
                    Err(e) if matches!(e, OdooError::ValidationError(_)) => {
                        let msg = call_value(recs, "_build_vat_error_message", &error_args, &Object::new())
                            .await?;
                        let Some(expected) = ref_vat(&country_code.to_lowercase()) else {
                            return Err(OdooError::internal(format!(
                                "no reference VAT number for country code {country_code:?}"
                            )));
                        };
                        return Err(OdooError::validation(format!(
                            "{}\n\nIf you are trying to input a European number, this is the expected format: {}",
                            msg.as_str().unwrap_or_default(),
                            expected,
                        )));
                    }
                    Err(e) => return Err(e),
                }
            }
            if validation.as_str() == Some("error") {
                let msg = call_value(recs, "_build_vat_error_message", &error_args, &Object::new()).await?;
                return Err(OdooError::validation(msg.as_str().unwrap_or_default().to_string()));
            } else {
                return Ok(vat_check_result(v!(""), Value::from(code_to_check.as_str())));
            }
        }

        // `country in eu_prefix_country_group.country_ids` and the country is
        // not one of the unprefixed exceptions: add the country prefix.
        let country_in_group = match &group_countries {
            Some(countries) => countries.contains(&country)?,
            None => false,
        };
        if vat_prefix.is_empty()
            && country_in_group
            && !EU_VAT_UNPREFIXED.contains(&country_code_value.as_str().unwrap_or_default())
        {
            let (vat, country_code) = run_vat_checks(
                recs,
                &rec_ids_value(&country)?,
                &Value::from(format!("{}{vat}", country_code_value.as_str().unwrap_or_default())),
                &Value::from(partner_name.as_str()),
                &validation.clone(),
            )
            .await?;
            return Ok(vat_check_result(vat, country_code));
        }

        Ok(vat_check_result(
            Value::from(vat_to_return.as_str()),
            Value::from(code_to_check.as_str()),
        ))
    }
}

/// A two-elements `(vat, country_code)` result, the tuple `_run_vat_checks`
/// returns in Python.
fn vat_check_result(vat: Value, country_code: Value) -> Ret {
    Ret::Value(Value::Tuple(vec![vat, country_code]))
}

method! {
    /// `_check_vat_number(self, country_code, vat_number)` (res_partner.py:1533):
    /// low-level method directly calling stdnum or our own specific method.
    async fn _check_vat_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_code: String = p.get("country_code", String::new())?;
        let vat_number: String = p.get("vat_number", String::new())?;
        p.done()?;
        // check_func = getattr(self, 'check_vat_' + country_code.lower(), None)
        let check_func_name = format!("check_vat_{}", country_code.to_lowercase());
        if recs.class().method_chain(&check_func_name).is_some() {
            let result = call_value(
                recs,
                &check_func_name,
                &[Value::from(vat_number.as_str())],
                &Object::new(),
            )
            .await?;
            return Ok(Ret::Value(Value::from(result.is_truthy())));
        }
        // check_func = getattr(stdnum.util.get_cc_module(country_code, 'vat'), 'is_valid', None)
        todo!(
            "TODO(port): res_partner.py:1536 uses stdnum.util.get_cc_module(.., 'vat').is_valid \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `_build_vat_error_message(self, country_code, wrong_vat, record_label)`
    /// (res_partner.py:1540).
    async fn _build_vat_error_message(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_code: String = p.get("country_code", String::new())?;
        let wrong_vat: String = p.get("wrong_vat", String::new())?;
        let record_label: String = p.get("record_label", String::new())?;
        p.done()?;

        let company = match recs.env().context().opt_int("company_id")? {
            Some(company_id) => recs.model("res.company").browse(vec![Id::Db(company_id)]),
            None => recs.env().company().await?,
        };

        let mut vat_label = "VAT".to_string();
        let company_country = company.get("country_id").await?;
        if company_country.is_truthy() {
            let company_country_recs = browse_country(recs, &company_country);
            let company_country_code = company_country_recs.get("code").await?;
            let company_vat_label = company_country_recs.get("vat_label").await?;
            if !country_code.is_empty()
                && company_country_code.as_str() == Some(country_code.as_str())
                && company_vat_label.is_truthy()
            {
                vat_label = company_vat_label.as_str().unwrap_or_default().to_string();
            }
        }

        let expected_note = match ref_vat(&country_code.to_lowercase()) {
            Some(expected_format) => format!(" \nNote: the expected format is {expected_format}"),
            None => String::new(),
        };

        // Catch use case where the record label is about the public user (name: False)
        if !record_label.contains("False") {
            Ok(Ret::Value(Value::from(format!(
                "\nThe {vat_label} number [{wrong_vat}] for {record_label} does not seem to be valid. {expected_note}"
            ))))
        } else {
            Ok(Ret::Value(Value::from(format!(
                "\nThe {vat_label} number [{wrong_vat}] does not seem to be valid. {expected_note}"
            ))))
        }
    }
}

method! {
    /// `_get_country_specific_vat_variants(self, normalized_vat, country_prefix)`
    /// (res_partner.py:1576): return additional formatted VAT values to
    /// consider during EDI partner matching.
    async fn _get_country_specific_vat_variants(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let normalized_vat: String = p.get("normalized_vat", String::new())?;
        let country_prefix: String = p.get("country_prefix", String::new())?;
        p.done()?;
        let mut vat_variants: Vec<Value> = Vec::new();
        if country_prefix.to_uppercase() == "CH" {
            let normalized_vat = normalized_vat.replace('-', "");
            let ch = recs
                .env()
                .ref_("base.ch", true)
                .await?
                .ok_or_else(|| OdooError::missing("No matching record found for external id 'base.ch'"))?;
            let (vat_formatted, _code) = run_vat_checks(
                recs,
                &rec_ids_value(&ch)?,
                &Value::from(normalized_vat.as_str()),
                &v!(""),
                &v!("setnull"),
            )
            .await?;
            if vat_formatted.is_truthy() {
                static SUFFIX_RE: LazyLock<Regex> =
                    LazyLock::new(|| Regex::new(r"\s*(TVA|IVA|MWST)?$").unwrap());
                let vat_base = SUFFIX_RE
                    .replace(vat_formatted.as_str().unwrap_or_default().to_uppercase().as_str(), "")
                    .to_string();
                for suffix in ["TVA", "IVA", "MWST"] {
                    vat_variants.push(Value::from(format!("{vat_base} {suffix}")));
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(vat_variants)))
    }
}

method! {
    /// `_get_vat_validation_method(self, country_code)` (res_partner.py:1591).
    ///
    /// Deviation: Python returns the callable (the bound method or the stdnum
    /// function); the port cannot carry a callable in a `Value`, so it returns
    /// the *name* of the model method to call, or a falsy value. Callers only
    /// test the truthiness of the result; the actual call goes through
    /// `_check_vat_number`, which performs the same lookup.
    async fn _get_vat_validation_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_code: String = p.get("country_code", String::new())?;
        p.done()?;
        let country_code = eu_extra_vat_codes_inv(&country_code.to_uppercase())
            .unwrap_or(country_code.as_str())
            .to_lowercase();
        let check_func_name = format!("check_vat_{country_code}");
        if recs.class().method_chain(&check_func_name).is_some() {
            return Ok(Ret::Value(Value::from(check_func_name.as_str())));
        }
        todo!(
            "TODO(port): res_partner.py:1594 uses stdnum.util.get_cc_module(.., 'vat') \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `_format_vat_number(self, country_code, vat)` (res_partner.py:1599):
    /// low-level method directly calling stdnum or our own specific method
    /// returning the formatted VAT.
    async fn _format_vat_number(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let country_code: String = p.get("country_code", String::new())?;
        let vat: String = p.get("vat", String::new())?;
        p.done()?;
        // If any localization module needs to define vat fix method for its
        // country then we give first priority to it.
        let format_func_name = format!("format_vat_{}", country_code.to_lowercase());
        if recs.class().method_chain(&format_func_name).is_some() {
            let formatted = call_value(
                recs,
                &format_func_name,
                &[Value::from(vat.as_str())],
                &Object::new(),
            )
            .await?;
            return Ok(Ret::Value(formatted));
        }
        todo!(
            "TODO(port): res_partner.py:1601 uses stdnum.util.get_cc_module(.., 'vat').compact \
             (third-party library python-stdnum)"
        )
    }
}

method! {
    /// `_validate_identifier(self, key, value, validation=False)`
    /// (res_partner.py:1610): run the per-identifier-type validator (if any)
    /// and return a uniform `{valid, value, example}` dict.
    async fn _validate_identifier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let key: String = p.get("key", String::new())?;
        let value: String = p.get("value", String::new())?;
        let validation: Value = p.get("validation", Value::Bool(false))?;
        p.done()?;
        // assert validation in (False, 'error', 'setnull')
        match validation.as_str() {
            None | Some("error") | Some("setnull") => {}
            other => {
                return Err(OdooError::internal(format!(
                    "assertion failed: validation in (False, 'error', 'setnull') (got {})",
                    other.map(Value::from).unwrap_or(Value::Bool(false)).py_repr(),
                )));
            }
        }
        let no_vat_validation = recs
            .env()
            .context()
            .get("no_vat_validation")
            .map(Value::is_truthy)
            .unwrap_or(false);
        let value = pi::normalize_identifier(&value);
        if value.is_none() || no_vat_validation {
            return Ok(Ret::Value(v!({
                "valid": true,
                "value": null,
                "example": null,
            })));
        }
        let value = value.unwrap();

        if let Some(tin_meta) = pi::TIN_METADATA.get(key.as_str()) {
            if let Some(country_code) = tin_meta.countries.codes().first() {
                let country = recs
                    .model("res.country")
                    .search(&v!([v!(["code", "=", *country_code])]), 0, Some(1), None)
                    .await?;
                let (tin, _country_code) = run_vat_checks(
                    recs,
                    &rec_ids_value(&country)?,
                    &Value::from(value.as_str()),
                    &v!(""),
                    &validation.clone(),
                )
                .await?;
                let example = if !tin_meta.examples.is_empty() {
                    Value::from_vec(tin_meta.examples.iter().copied())
                } else {
                    tin_meta.placeholder.map(Value::from).unwrap_or(Value::Null)
                };
                return Ok(Ret::Value(v!({
                    "valid": tin.is_truthy(),
                    "value": tin,
                    "example": example,
                })));
            }
        }

        let all_metadata = call_value(recs, "_get_all_identifiers_metadata", &[], &Object::new()).await?;
        let metadata = all_metadata.get(&key).cloned().unwrap_or(Value::object());
        let example = metadata_example(&metadata);
        let mut validation_vals = Object::new();
        validation_vals.insert("valid".into(), Value::Bool(true));
        validation_vals.insert("value".into(), Value::from(value.as_str()));
        validation_vals.insert("example".into(), example.clone());

        // For VAT-like identifiers (that are not in `vat` field) without a
        // dedicated validator, fallback to eu_vat.validate only when the value
        // looks like a prefixed EU VAT (starts with a 2-letter code).
        let category = metadata.get("category").and_then(Value::as_str);
        let prefix = value.chars().take(2).collect::<String>();
        let mut validation_function = base_identifier_metadata(&key).and_then(|meta| meta.validation_function);
        if validation_function.is_none()
            && category == Some("VAT")
            && prefix.chars().count() == 2
            && EU_VAT_MEMBER_STATES.contains(&prefix.to_lowercase().as_str())
        {
            validation_function = Some(eu_vat_validate as pi::ValidationFn);
        }

        if let Some(function) = validation_function {
            match function(&value) {
                Err(_) => {
                    validation_vals.insert("valid".into(), Value::Bool(false));
                }
                Ok(value_normalized) => {
                    validation_vals.insert("value".into(), Value::from(value_normalized.as_str()));
                }
            }
        }

        let valid = validation_vals.get("valid").map(Value::is_truthy).unwrap_or(false);
        if !valid && validation.as_str() == Some("error") {
            let identifier_label = call_value(
                recs,
                "_get_identifier_label",
                &[Value::from(key.as_str())],
                &Object::new(),
            )
            .await?;
            let value = validation_vals.get("value").cloned().unwrap_or(Value::Null);
            let example = match &example {
                Value::Null => None,
                Value::Str(s) => Some(s.as_str()),
                _ => example.as_str(),
            };
            return Err(OdooError::validation(pi::validation_error_message(
                identifier_label.as_str().unwrap_or_default(),
                value.as_str().unwrap_or_default(),
                example,
            )));
        }
        if !valid && validation.as_str() == Some("setnull") {
            logger().warning(format!(
                "Invalid identifier {} for key {}. Returning None.",
                validation_vals.get("value").map(Value::py_repr).unwrap_or_default(),
                key,
            ));
            validation_vals.insert("value".into(), Value::Null);
        }
        Ok(Ret::Value(Value::Object(validation_vals)))
    }
}

method! {
    /// `_validate_identifier_by_scheme(self, scheme, value, validation=False)`
    /// (res_partner.py:1653).
    async fn _validate_identifier_by_scheme(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let scheme: String = p.get("scheme", String::new())?;
        let value: Value = p.get("value", Value::Null)?;
        let validation: Value = p.get("validation", Value::Bool(false))?;
        p.done()?;
        match validation.as_str() {
            None | Some("error") | Some("setnull") => {}
            _ => {
                return Err(OdooError::internal(
                    "assertion failed: validation in (False, 'error', 'setnull')",
                ));
            }
        }
        let by_scheme =
            call_value(recs, "_get_all_identifiers_metadata_by_scheme", &[], &Object::new()).await?;
        let Some(meta) = by_scheme.get(&scheme) else {
            // Needs to return True to handle `odemo` scheme
            return Ok(Ret::Value(v!({
                "valid": true,
                "scheme": scheme,
                "value": value,
                "key": null,
                "example": null,
            })));
        };
        let key = meta.get("key").cloned().unwrap_or(Value::Null);
        let validation = call_value(
            recs,
            "_validate_identifier",
            &[key.clone(), value.clone()],
            &vals! {"validation": validation},
        )
        .await?;
        let mut result = Object::new();
        result.insert("scheme".into(), Value::from(scheme.as_str()));
        result.insert("key".into(), key);
        if let Value::Object(validation) = validation {
            for (k, v) in &validation {
                result.insert(k.clone(), v.clone());
            }
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_format_identifier(self, identifier_type, value)` (res_partner.py:1664).
    async fn _format_identifier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let identifier_type: String = p.get("identifier_type", String::new())?;
        let value: String = p.get("value", String::new())?;
        p.done()?;
        let Some(value) = pi::normalize_identifier(&value) else {
            return Ok(Ret::Value(Value::Null));
        };
        // The `format` entry of the metadata is a callable, which cannot
        // travel in a `Value`: resolve it in the base tables (see the unit
        // status file for the limitation with overrides).
        let format_function = base_identifier_metadata(&identifier_type).and_then(|meta| meta.format_function);
        if let Some(format_function) = format_function {
            return Ok(Ret::Value(Value::from(format_function(&value))));
        }
        Ok(Ret::Value(Value::from(value.as_str())))
    }
}

/// The filter of `_pick_preferred_identifier`: `(key, value, metadata,
/// priorities) -> bool`.
type PickFilter = fn(&str, &Value, &Object, &Object) -> bool;

/// The sort key of `_pick_preferred_identifier`: `(key, value, metadata,
/// priorities) -> Value` (a tuple, compared like Python).
type PickSort = fn(&str, &Value, &Object, &Object) -> Value;

/// The body of `_pick_preferred_identifier` (res_partner.py:1673): pick the
/// best identifier from a candidates dict. Python passes `filter_func` /
/// `sort_key` callables; the port cannot carry a callable through a dynamic
/// call, so the registered method only supports the no-filter/no-sort form
/// and the two model helpers below use this private function directly.
async fn pick_preferred(
    recs: &Records,
    identifiers: &Object,
    filter: Option<PickFilter>,
    sort: Option<PickSort>,
    priorities: &Object,
) -> OdooResult<Object> {
    let mut candidates: Vec<(String, Value, Object)> = Vec::new();
    for (key, value) in identifiers {
        let all_metadata =
            call_value(recs, "_get_all_identifiers_metadata", &[], &Object::new()).await?;
        let meta = all_metadata.get(key).cloned().unwrap_or(Value::object());
        let meta = meta.as_object().cloned().unwrap_or_default();
        if let Some(filter) = filter {
            if !filter(key, value, &meta, priorities) {
                continue;
            }
        }
        candidates.push((key.clone(), value.clone(), meta));
    }
    if candidates.is_empty() {
        return Ok(Object::new());
    }
    if let Some(sort) = sort {
        let mut keyed: Vec<(Value, (String, Value, Object))> = candidates
            .into_iter()
            .map(|(key, value, meta)| (sort(&key, &value, &meta, priorities), (key, value, meta)))
            .collect();
        keyed.sort_by(|a, b| a.0.py_cmp(&b.0).unwrap_or(Ordering::Equal));
        candidates = keyed.into_iter().map(|(_, candidate)| candidate).collect();
    }
    let (winner_key, winner_value, winner_meta) = candidates.remove(0);
    let winner_meta = Value::Object(winner_meta);
    let winner_meta = call_value(
        recs,
        "_lazy_translate_additional_identifiers_metadata",
        &[winner_meta],
        &Object::new(),
    )
    .await?;
    let mut winner = Object::new();
    winner.insert("key".into(), Value::from(winner_key.as_str()));
    winner.insert("value".into(), winner_value);
    if let Value::Object(winner_meta) = winner_meta {
        for (key, value) in &winner_meta {
            winner.insert(key.clone(), value.clone());
        }
    }
    Ok(winner)
}

method! {
    /// `_pick_preferred_identifier(self, identifiers, filter_func=None, sort_key=None)`
    /// (res_partner.py:1673): pick the best identifier from a candidates
    /// dict, as `{key, value, **metadata}` of the winner (empty dict if no
    /// candidate). The callable parameters are refused through a dynamic
    /// call (see [`pick_preferred`]).
    async fn _pick_preferred_identifier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let identifiers: Value = p.get("identifiers", Value::object())?;
        let filter_func: Value = p.get("filter_func", Value::Bool(false))?;
        let sort_key: Value = p.get("sort_key", Value::Bool(false))?;
        p.done()?;
        if filter_func.is_truthy() || sort_key.is_truthy() {
            return Err(OdooError::internal(
                "_pick_preferred_identifier: the port cannot carry a function value through a \
                 dynamic call (use the model's _get_preferred_* helpers instead)",
            ));
        }
        let identifiers = identifiers.as_object().cloned().unwrap_or_default();
        let priorities = Object::new();
        let winner = pick_preferred(recs, &identifiers, None, None, &priorities).await?;
        Ok(Ret::Value(Value::Object(winner)))
    }
}

method! {
    /// `_compute_available_additional_identifiers_metadata(self)`
    /// (res_partner.py:1700).
    async fn _compute_available_additional_identifiers_metadata(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let stored = partner.get("additional_identifiers").await?;
            let stored = stored.as_object();
            let all =
                call_value(recs, "_get_all_additional_identifiers_metadata", &[], &Object::new())
                    .await?;
            let country_code = partner.get("country_code").await?;
            let mut vals = Object::new();
            if let Some(all) = all.as_object() {
                for (key, metadata) in all {
                    // Resolve lazy translations now: JSON would otherwise
                    // stringify them in a frame where no language can be
                    // detected.
                    let countries = metadata.get("countries");
                    let countries_truthy = countries.map(Value::is_truthy).unwrap_or(false);
                    let country_matches = countries_truthy
                        && countries
                            .and_then(Value::as_slice)
                            .map(|codes| codes.iter().any(|c| c.as_str() == country_code.as_str()))
                            .unwrap_or(false);
                    if !countries_truthy
                        || country_matches
                        || stored.map(|s| s.contains_key(key)).unwrap_or(false)
                    {
                        let translated = call_value(
                            recs,
                            "_lazy_translate_additional_identifiers_metadata",
                            &[metadata.clone()],
                            &Object::new(),
                        )
                        .await?;
                        vals.insert(key.clone(), translated);
                    }
                }
            }
            // Pops out the default 'OTHER' only if another 'EN' identifier is
            // available
            let has_other_en = vals.iter().any(|(key, metadata)| {
                key != "OTHER" && metadata.get("category").and_then(Value::as_str) == Some("EN")
            });
            if has_other_en {
                vals.shift_remove("OTHER");
            }
            partner
                .set("available_additional_identifiers_metadata", Value::Object(vals))
                .await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_lazy_translate_additional_identifiers_metadata(self, metadata)`
    /// (res_partner.py:1717): resolve lazy translation in additional
    /// identifier metadata. The port has no `LazyGettext` -- the metadata
    /// labels are already static English strings, so this is the identity.
    async fn _lazy_translate_additional_identifiers_metadata(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let metadata: Value = p.get("metadata", Value::object())?;
        p.done()?;
        Ok(Ret::Value(metadata))
    }
}

method! {
    /// `_get_additional_identifier(self, identifier_type)` (res_partner.py:1724):
    /// convenience getter for an entry of the JSON.
    async fn _get_additional_identifier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let identifier_type: String = p.get("identifier_type", String::new())?;
        p.done()?;
        if recs.is_empty() {
            return Ok(Ret::Value(Value::Null));
        }
        recs.ensure_one()?;
        let identifiers = recs.get("additional_identifiers").await?;
        // Python `(self.additional_identifiers or {}).get(identifier_type)`
        let value = identifiers.get(&identifier_type).cloned().unwrap_or(Value::Null);
        Ok(Ret::Value(value))
    }
}

method! {
    /// `_set_additional_identifier(self, identifier_type, value)`
    /// (res_partner.py:1731): write helper for adding identifier in the JSON.
    /// It validates, normalizes, deduces siblings and inserts the value.
    async fn _set_additional_identifier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let identifier_type: String = p.get("identifier_type", String::new())?;
        let value: Value = p.get("value", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        if identifier_type.is_empty() {
            return Ok(Ret::None);
        }
        let mut identifiers = match recs.get("additional_identifiers").await? {
            Value::Object(identifiers) => identifiers,
            _ => Object::new(),
        };
        if !value.is_truthy() {
            identifiers.shift_remove(&identifier_type);
            recs.set("additional_identifiers", Value::Object(identifiers)).await?;
            return Ok(Ret::None);
        }
        // possibly raises ValidationError
        let validation = call_value(
            recs,
            "_validate_identifier",
            &[Value::from(identifier_type.as_str()), value.clone(), v!("error")],
            &Object::new(),
        )
        .await?;
        let normalized_value = validation.get("value").cloned().unwrap_or(Value::Null);
        identifiers.insert(identifier_type.clone(), normalized_value.clone()); // set the normalized value
        let deduced = pi::get_deduced_identifiers(
            &identifier_type,
            normalized_value.as_str().unwrap_or_default(),
        );
        // json needs to be fully reassigned each time
        for (key, value) in deduced {
            identifiers.insert(key.to_string(), Value::from(value.as_str()));
        }
        recs.set("additional_identifiers", Value::Object(identifiers)).await?;
        Ok(Ret::None)
    }
}

method! {
    /// `_get_all_identifiers(self, enrich=False)` (res_partner.py:1749):
    /// combined VAT + additional identifiers of the commercial partner. With
    /// `enrich`, also include identifiers derivable from the stored ones
    /// (e.g. FR_SIRET => FR_SIREN).
    async fn _get_all_identifiers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let enrich: bool = p.get("enrich", false)?;
        p.done()?;
        recs.ensure_one()?;
        let partner = recs.recs("commercial_partner_id").await?;
        let mut identifiers = match partner.get("additional_identifiers").await? {
            Value::Object(identifiers) => identifiers,
            _ => Object::new(),
        };
        let vat = partner.get("vat").await?;
        if let Some(vat) = vat.as_str() {
            if !pi::is_identifier_void(vat) {
                let country_code = partner.get("country_code").await?;
                let key = country_code
                    .as_str()
                    .and_then(pi::get_tin_metadata_of_country)
                    .map(|(key, _)| key)
                    .unwrap_or("TIN");
                identifiers.insert(key.to_string(), Value::from(vat));
            }
        }
        let mut result = Object::new();
        if enrich {
            for (identifier_type, value) in &identifiers {
                if let Some(value) = value.as_str() {
                    for (key, value) in pi::get_deduced_identifiers(identifier_type, value) {
                        result.insert(key.to_string(), Value::from(value.as_str()));
                    }
                }
            }
        }
        for (key, value) in identifiers {
            result.insert(key, value);
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_all_identifiers_metadata(self)` (res_partner.py:1766): a dict
    /// with the metadata of every known identifier: the TIN ones, which
    /// describe the generic `vat` field, plus the additional ones.
    async fn _get_all_identifiers_metadata(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut result = Object::new();
        for (key, metadata) in pi::TIN_METADATA.iter() {
            result.insert((*key).to_string(), identifier_metadata_to_value(metadata));
        }
        let additional =
            call_value(recs, "_get_all_additional_identifiers_metadata", &[], &Object::new()).await?;
        if let Value::Object(additional) = additional {
            for (key, metadata) in additional {
                result.insert(key, metadata);
            }
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_allowed_identifier_metadata_keys(self)` (res_partner.py:1776):
    /// metadata keys an identifier may declare. Localizations extend it with
    /// the keys they read themselves. Deviation: Python returns a set, the
    /// port a list (consumers only test membership).
    async fn _get_allowed_identifier_metadata_keys(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!([
            "category", "countries", "display_optional", "examples", "format", "help", "label",
            "placeholder", "scheme", "sequence", "synced", "validation_function",
        ])))
    }
}

method! {
    /// `_get_all_identifiers_metadata_by_scheme(self)` (res_partner.py:1785).
    async fn _get_all_identifiers_metadata_by_scheme(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let all = call_value(recs, "_get_all_identifiers_metadata", &[], &Object::new()).await?;
        let mut result = Object::new();
        if let Value::Object(all) = all {
            for (key, metadata) in &all {
                let Some(scheme) = metadata.get("scheme").and_then(Value::as_str) else {
                    continue;
                };
                let mut entry = Object::new();
                entry.insert("key".into(), Value::from(key.as_str()));
                if let Some(metadata) = metadata.as_object() {
                    for (key, value) in metadata {
                        entry.insert(key.clone(), value.clone());
                    }
                }
                result.insert(scheme.to_string(), Value::Object(entry));
            }
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_all_additional_identifiers_metadata(self)` (res_partner.py:1793):
    /// the metadata of the identifiers available in `additional_identifiers`.
    /// TO BE OVERRIDDEN by modules that want to add or modify the default
    /// metadata.
    async fn _get_all_additional_identifiers_metadata(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut result = Object::new();
        for (key, metadata) in pi::ADDITIONAL_IDENTIFIERS_METADATA.iter() {
            result.insert((*key).to_string(), identifier_metadata_to_value(metadata));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_get_legal_entity_category_priority(self)` (res_partner.py:1802).
    async fn _get_legal_entity_category_priority(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!({"EN": 0, "VAT": 1, "TIN": 1, "GST": 1, "CN": 2})))
    }
}

method! {
    /// `_get_tax_category_priority(self)` (res_partner.py:1806).
    async fn _get_tax_category_priority(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!({"VAT": 0, "TIN": 0, "GST": 0})))
    }
}

method! {
    /// `_get_identifier_label(self, identifier_key)` (res_partner.py:1810):
    /// return the label of an identifier given its key.
    async fn _get_identifier_label(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let identifier_key: String = p.get("identifier_key", String::new())?;
        p.done()?;
        let all = call_value(recs, "_get_all_identifiers_metadata", &[], &Object::new()).await?;
        let label = all
            .get(&identifier_key)
            .and_then(|metadata| metadata.get("label"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        Ok(Ret::Value(Value::from(label)))
    }
}

method! {
    /// `_is_individual_identifier(self, identifier_key)` (res_partner.py:1815):
    /// whether the identifier represents an individual (e.g. a citizen
    /// number).
    async fn _is_individual_identifier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let identifier_key: String = p.get("identifier_key", String::new())?;
        p.done()?;
        let all = call_value(recs, "_get_all_identifiers_metadata", &[], &Object::new()).await?;
        let category = all
            .get(&identifier_key)
            .and_then(|metadata| metadata.get("category"))
            .and_then(Value::as_str);
        Ok(Ret::Value(Value::from(
            category.map(|c| pi::INDIVIDUAL_CATEGORIES.contains(&c)).unwrap_or(false),
        )))
    }
}

method! {
    /// `_is_company_identifier(self, identifier_key)` (res_partner.py:1820):
    /// whether the identifier represents a company (a tax number or an
    /// enterprise number). Identifiers without a category fall on the company
    /// side, like `is_company` defaults to False.
    async fn _is_company_identifier(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let identifier_key: String = p.get("identifier_key", String::new())?;
        p.done()?;
        let all = call_value(recs, "_get_all_identifiers_metadata", &[], &Object::new()).await?;
        let category = all
            .get(&identifier_key)
            .and_then(|metadata| metadata.get("category"))
            .and_then(Value::as_str);
        Ok(Ret::Value(Value::from(match category {
            None => true,
            Some(category) => pi::COMPANY_CATEGORIES.contains(&category),
        })))
    }
}

method! {
    /// `_is_geolocalized(self)` (res_partner.py:1826).
    async fn _is_geolocalized(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let latitude = recs.get("partner_latitude").await?;
        let longitude = recs.get("partner_longitude").await?;
        Ok(Ret::Value(Value::from(latitude.is_truthy() || longitude.is_truthy())))
    }
}

/// The filter of `_get_preferred_legal_entity_identifier_vals` /
/// `_get_preferred_tax_identifier_vals`:
/// `lambda k, v, m: m.get('category') in priorities or k == 'TIN'`.
fn preferred_identifier_filter(
    key: &str,
    _value: &Value,
    meta: &Object,
    priorities: &Object,
) -> bool {
    let category = meta.get("category").and_then(Value::as_str).unwrap_or_default();
    priorities.contains_key(category) || key == "TIN"
}

/// The sort key of `_get_preferred_legal_entity_identifier_vals`:
/// `(m.get('sequence', 100), priorities.get(m.get('category'), 100))`.
fn legal_entity_sort_key(_key: &str, _value: &Value, meta: &Object, priorities: &Object) -> Value {
    let sequence = meta.get("sequence").and_then(Value::as_i64).unwrap_or(100);
    let category = meta.get("category").and_then(Value::as_str).unwrap_or_default();
    let priority = priorities.get(category).and_then(Value::as_i64).unwrap_or(100);
    Value::Tuple(vec![Value::Int(sequence), Value::Int(priority)])
}

/// The sort key of `_get_preferred_tax_identifier_vals`:
/// `(priorities.get(m.get('category'), 100), m.get('sequence', 100))`.
fn tax_sort_key(_key: &str, _value: &Value, meta: &Object, priorities: &Object) -> Value {
    let sequence = meta.get("sequence").and_then(Value::as_i64).unwrap_or(100);
    let category = meta.get("category").and_then(Value::as_str).unwrap_or_default();
    let priority = priorities.get(category).and_then(Value::as_i64).unwrap_or(100);
    Value::Tuple(vec![Value::Int(priority), Value::Int(sequence)])
}

method! {
    /// `_get_preferred_legal_entity_identifier_vals(self)` (res_partner.py:1830):
    /// return a dict `{'scheme': scheme, 'value': value, ...metadata}` of the
    /// preferred legal entity identifier for the given partner. The selection
    /// is based on the following rules:
    /// 1. It must be a legal entity identifier (e.g. company number, Tax ID,
    ///    citizen card number).
    /// 2. Among those, it picks the one with the lowest sequence, THEN the
    ///    "best" category (see `_get_legal_entity_category_priority`).
    /// 3. If no such identifier is found, an empty dict is returned.
    async fn _get_preferred_legal_entity_identifier_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let partner = recs.recs("commercial_partner_id").await?;
        let priorities =
            call_value(recs, "_get_legal_entity_category_priority", &[], &Object::new()).await?;
        let priorities = priorities.as_object().cloned().unwrap_or_default();
        let identifiers = partner
            .call("_get_all_identifiers", &[Value::Bool(true)], &Object::new())
            .await?;
        let identifiers = ret_object(identifiers, "_get_all_identifiers")?;
        let winner = pick_preferred(
            recs,
            &identifiers,
            Some(preferred_identifier_filter),
            Some(legal_entity_sort_key),
            &priorities,
        )
        .await?;
        Ok(Ret::Value(Value::Object(winner)))
    }
}

method! {
    /// `_get_preferred_tax_identifier_vals(self)` (res_partner.py:1847):
    /// return a dict `{'scheme': scheme, 'value': value, ...metadata}` of the
    /// preferred tax identifier for the given partner. The selection is based
    /// on the following rules:
    /// 1. It must be a valid tax identifier (e.g. company number, Tax ID).
    /// 2. Among those, it picks the one with the "best" category (see
    ///    `_get_tax_category_priority`), THEN ties with the sequence.
    /// 3. If no such identifier is found, an empty dict is returned.
    async fn _get_preferred_tax_identifier_vals(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let partner = recs.recs("commercial_partner_id").await?;
        let priorities = call_value(recs, "_get_tax_category_priority", &[], &Object::new()).await?;
        let priorities = priorities.as_object().cloned().unwrap_or_default();
        let identifiers = partner
            .call("_get_all_identifiers", &[Value::Bool(true)], &Object::new())
            .await?;
        let identifiers = ret_object(identifiers, "_get_all_identifiers")?;
        let winner = pick_preferred(
            recs,
            &identifiers,
            Some(preferred_identifier_filter),
            Some(tax_sort_key),
            &priorities,
        )
        .await?;
        Ok(Ret::Value(Value::Object(winner)))
    }
}

/// The `Object` a dynamic call returned, for calls that return a dict.
fn ret_object(ret: odoo_orm::method::Ret, what: &str) -> OdooResult<Object> {
    match ret {
        odoo_orm::method::Ret::Value(value) => Ok(value.as_object().cloned().unwrap_or_default()),
        odoo_orm::method::Ret::None => Ok(Object::new()),
        _ => Err(OdooError::internal(format!("{what} did not return a dict"))),
    }
}

method! {
    /// `_deduce_additional_identifiers_from_vat(self)` (res_partner.py:1864):
    /// populate identifiers derivable from the VAT (e.g. BE_VAT => BE_EN).
    async fn _deduce_additional_identifiers_from_vat(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            let vat = partner.get("vat").await?;
            let country_code = partner.get("country_code").await?;
            let (Some(vat), Some(country_code)) = (vat.as_str(), country_code.as_str()) else {
                continue;
            };
            let Some((vat_key, _metadata)) = pi::get_tin_metadata_of_country(country_code) else {
                continue;
            };
            let deduced = pi::get_deduced_identifiers(vat_key, vat);
            if deduced.is_empty() {
                continue;
            }
            let mut identifiers = match partner.get("additional_identifiers").await? {
                Value::Object(identifiers) => identifiers,
                _ => Object::new(),
            };
            // Only keep deduced identifiers that are actually valid: a VAT
            // does not always map to a well-formed companion id (e.g. a
            // 13-digit RO fiscal code is not a valid 10-digit CUI).
            let mut to_update = Object::new();
            for (key, value) in &deduced {
                let already_stored = identifiers
                    .get(*key)
                    .and_then(Value::as_str)
                    .map(|stored| stored == value.as_str())
                    .unwrap_or(false);
                if already_stored {
                    continue;
                }
                let validation = call_value(
                    recs,
                    "_validate_identifier",
                    &[Value::from(*key), Value::from(value.as_str())],
                    &Object::new(),
                )
                .await?;
                if validation.get("valid").map(Value::is_truthy).unwrap_or(false) {
                    to_update.insert((*key).to_string(), Value::from(value.as_str()));
                }
            }
            if to_update.is_empty() {
                continue;
            }
            for (key, value) in &to_update {
                identifiers.insert(key.clone(), value.clone());
            }
            // Use mail_notrack to avoid triggering mail tracking, which would
            // recompute tracked computed fields (e.g. vies_valid) mid-inverse.
            let written = partner
                .with_context(vals! {"mail_notrack": Value::Bool(true)})
                .set("additional_identifiers", Value::Object(identifiers))
                .await;
            if let Err(e) = written {
                if matches!(e, OdooError::ValidationError(_)) {
                    logger().info(format!(
                        "Skipped {}: deduced identifier from {} could not be validated.",
                        Value::Object(to_update.clone()).py_repr(),
                        vat_key,
                    ));
                    continue;
                }
                return Err(e);
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_clean_additional_identifiers(self, vals)` (res_partner.py:1892):
    /// pre-write filter on a `vals` dict:
    /// - drop unknown keys (with a warning log)
    /// - reject malformed values (raises ValidationError)
    /// - normalize
    /// - add deduced identifiers.
    ///
    /// Deviation: Python mutates `vals` in place; the port cannot mutate the
    /// caller's dict through a dynamic call, so the cleaned dict is *returned*
    /// and the caller (`create` / `write`, ported by unit base-res-partner)
    /// must use the returned value.
    async fn _clean_additional_identifiers(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let Some(additional) = vals.get("additional_identifiers") else {
            return Ok(Ret::Value(Value::Object(vals)));
        };
        let Some(identifiers) = additional.as_object() else {
            return Ok(Ret::Value(Value::Object(vals)));
        };
        let mut cleaned = Object::new();
        for (key, value) in identifiers {
            let metadata =
                call_value(recs, "_get_all_additional_identifiers_metadata", &[], &Object::new())
                    .await?;
            if !metadata.get(key).map(Value::is_truthy).unwrap_or(false) {
                logger().warning(format!(
                    " Skipped {}: identifier {} is not in supported identifiers.",
                    value.py_repr(),
                    key,
                ));
                continue;
            }
            if !value.is_truthy() {
                continue;
            }
            // possibly raises ValidationError
            let result = call_value(
                recs,
                "_validate_identifier",
                &[Value::from(key.as_str()), value.clone(), v!("error")],
                &Object::new(),
            )
            .await?;
            cleaned.insert(key.clone(), result.get("value").cloned().unwrap_or(Value::Null));
        }
        // Compute deduced identifiers (e.g. FR_SIRET => FR_SIREN). Only keep
        // the well-formed ones.
        let cleaned_keys: Vec<String> = cleaned.keys().cloned().collect();
        for key in cleaned_keys {
            let Some(value) = cleaned.get(&key).and_then(Value::as_str) else {
                continue;
            };
            for (deduced_key, deduced_value) in pi::get_deduced_identifiers(&key, value) {
                if !cleaned.contains_key(deduced_key) {
                    let validation = call_value(
                        recs,
                        "_validate_identifier",
                        &[Value::from(deduced_key), Value::from(deduced_value.as_str())],
                        &Object::new(),
                    )
                    .await?;
                    if validation.get("valid").map(Value::is_truthy).unwrap_or(false) {
                        cleaned.insert(deduced_key.to_string(), Value::from(deduced_value.as_str()));
                    }
                }
            }
        }
        let mut vals = vals;
        vals.insert("additional_identifiers".into(), Value::Object(cleaned));
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `_deduce_country_code(self)` (res_partner.py:1918): deduce the country
    /// code based on the information available.
    async fn _deduce_country_code(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let country = recs.get("country_id").await?;
        let vat = recs.get("vat").await?;
        let (_vat, country_code) = run_vat_checks(recs, &country, &vat, &v!(""), &Value::Bool(false)).await?;
        if country_code.is_truthy() {
            return Ok(Ret::Value(country_code));
        }
        Ok(Ret::Value(recs.get("country_code").await?))
    }
}

method! {
    /// `_get_identifier_fields(self)` (res_partner.py:1930): to be extended by
    /// localization, used for the partner_autocomplete.
    async fn _get_identifier_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(["vat"])))
    }
}

// -------------------------------------------------------------------------
// ResPartnerIndustry (res_partner.py:2482)
// -------------------------------------------------------------------------

/// `class ResPartnerIndustry(models.Model)` (res_partner.py:2482): `Key
/// Standard Industrial Classification codes`.
pub struct ResPartnerIndustry;

impl ModelDef for ResPartnerIndustry {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.partner.industry").description("Industry").order("name, id")
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").translate(true),
            FieldDef::char("full_name").string("Full Name").translate(true),
            FieldDef::boolean("active").string("Active").default(v!(true)),
        ]
    }
}

// -------------------------------------------------------------------------
// Tests (the pieces that need no database)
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

    use odoo_orm::model_class::{MethodChain, ModelClass};
    use odoo_orm::registry::Registry;

    /// A `res.partner` model class carrying this unit's methods (plus a bare
    /// `res.country`, which `browse_country` resolves), in a detached
    /// environment (no database involved).
    fn partner_recs() -> Records {
        let mut registry = Registry::init("base_res_partner_2", Vec::new());
        let mut class = ModelClass::new("res.partner", ModelMeta::new("res.partner"));
        for method in ResPartner2.methods() {
            class.methods.insert(
                method.name.to_string(),
                Arc::new(MethodChain::from_methods(vec![method])),
            );
        }
        registry.set_model("res.partner", Arc::new(class));
        registry.set_model(
            "res.country",
            Arc::new(ModelClass::new("res.country", ModelMeta::new("res.country"))),
        );
        let env = odoo_orm::environments::Environment::detached(Arc::new(registry));
        env.model("res.partner")
    }

    /// The `Value` a call returned (test helper).
    async fn call(recs: &Records, method: &str, args: &[Value]) -> Value {
        match recs.call(method, args, &Object::new()).await.unwrap() {
            odoo_orm::method::Ret::Value(value) => value,
            other => panic!("expected a value from {method}, got {other:?}"),
        }
    }

    #[test]
    fn test_eu_extra_vat_codes_inv() {
        assert_eq!(eu_extra_vat_codes_inv("EL"), Some("GR"));
        assert_eq!(eu_extra_vat_codes_inv("XI"), Some("GB"));
        assert_eq!(eu_extra_vat_codes_inv("BE"), None);
    }

    #[test]
    fn test_ref_vat() {
        assert_eq!(ref_vat("be"), Some("BE0477472701"));
        assert_eq!(ref_vat("gr"), Some("EL123456783"));
        assert_eq!(ref_vat("xx"), None);
    }

    #[test]
    fn test_rec_ids_value_and_browse_country() {
        let recs = partner_recs();
        let empty = recs.browse(());
        assert_eq!(rec_ids_value(&empty).unwrap(), Value::Bool(false));
        let one = recs.browse(vec![Id::Db(42)]);
        assert_eq!(rec_ids_value(&one).unwrap(), v!([42]));
        let browsed = browse_country(&recs, &v!(42));
        assert_eq!(browsed.ids(), vec![Id::Db(42)]);
        let browsed = browse_country(&recs, &Value::Bool(false));
        assert!(browsed.is_empty());
    }

    #[test]
    fn test_util_clean() {
        // stdnum.util.clean(vat, ' -.')
        assert_eq!(util_clean("179 206 0346", " -."), "1792060346");
        assert_eq!(util_clean("CHE-123.456.788", " -."), "CHE123456788");
        assert_eq!(util_clean("  42  ", " -."), "42");
    }

    #[test]
    fn test_get_all_identifiers_metadata_merges_both_tables() {
        block_on(async {
        let recs = partner_recs();
        let all = call(&recs, "_get_all_identifiers_metadata", &[]).await;
        let all = all.as_object().unwrap();
        // TIN entries and additional entries
        assert!(all.contains_key("BE_VAT"));
        assert!(all.contains_key("OTHER"));
        // the entries are dicts with the allowed metadata keys
        let be_vat = all.get("BE_VAT").unwrap();
        assert_eq!(be_vat.get("category").and_then(Value::as_str), Some("VAT"));
        assert_eq!(
            be_vat.get("countries").and_then(Value::as_slice).map(|c| c.to_vec()),
            Some(vec![v!("BE")]),
        );
        });
    }

    #[test]
    fn test_get_all_additional_identifiers_metadata() {
        block_on(async {
        let recs = partner_recs();
        let additional = call(&recs, "_get_all_additional_identifiers_metadata", &[]).await;
        let additional = additional.as_object().unwrap();
        assert!(additional.contains_key("OTHER"));
        let other = additional.get("OTHER").unwrap();
        assert_eq!(other.get("category").and_then(Value::as_str), Some("EN"));
        assert_eq!(other.get("countries"), Some(&Value::Bool(false)));
        });
    }

    #[test]
    fn test_validate_identifier_passes_plain_values() {
        block_on(async {
        let recs = partner_recs();
        // 'OTHER' has no validator: the value is kept as is
        let result = call(&recs, "_validate_identifier", &[v!("OTHER"), v!("123456")]).await;
        assert_eq!(result.get("valid").map(Value::is_truthy), Some(true));
        assert_eq!(result.get("value").and_then(Value::as_str), Some("123456"));
        assert_eq!(result.get("example"), Some(&Value::Null));
        });
    }

    #[test]
    fn test_validate_identifier_void_values() {
        block_on(async {
        let recs = partner_recs();
        // normalize_identifier maps the void placeholders to None
        for void in ["/", "na", "NA", ""] {
            let result = call(&recs, "_validate_identifier", &[v!("OTHER"), v!(void)]).await;
            assert_eq!(result.get("valid").map(Value::is_truthy), Some(true));
            assert_eq!(result.get("value"), Some(&Value::Null), "{void}");
        }
        });
    }

    #[test]
    fn test_validate_identifier_normalizes_spaces() {
        block_on(async {
        let recs = partner_recs();
        let result = call(&recs, "_validate_identifier", &[v!("OTHER"), v!("  BE 0477472701 ")])
            .await;
        assert_eq!(result.get("value").and_then(Value::as_str), Some("BE 0477472701"));
        });
    }

    #[test]
    fn test_validate_identifier_by_scheme_unknown() {
        block_on(async {
        let recs = partner_recs();
        let result = call(&recs, "_validate_identifier_by_scheme", &[v!("odemo"), v!("whatever")])
            .await;
        // Needs to return True to handle `odemo` scheme
        assert_eq!(result.get("valid").map(Value::is_truthy), Some(true));
        assert_eq!(result.get("scheme").and_then(Value::as_str), Some("odemo"));
        assert_eq!(result.get("key"), Some(&Value::Null));
        });
    }

    #[test]
    fn test_format_identifier_without_format_function() {
        block_on(async {
        let recs = partner_recs();
        // 'OTHER' has no format function: the value is returned as is
        let result = call(&recs, "_format_identifier", &[v!("OTHER"), v!(" 42 ")]).await;
        assert_eq!(result.as_str(), Some("42"));
        // a void value gives None
        let result = call(&recs, "_format_identifier", &[v!("OTHER"), v!("/")]).await;
        assert_eq!(result, Value::Null);
        });
    }

    #[test]
    fn test_pick_preferred_identifier() {
        block_on(async {
        let recs = partner_recs();
        let identifiers = vals! {"OTHER": "123", "MY_KEY": "abc"};
        let winner = call(&recs, "_pick_preferred_identifier", &[Value::Object(identifiers)]).await;
        // without a sort key, the first candidate wins; the metadata of the
        // winner is merged in
        assert_eq!(winner.get("key").and_then(Value::as_str), Some("OTHER"));
        assert_eq!(winner.get("value").and_then(Value::as_str), Some("123"));
        assert_eq!(winner.get("category").and_then(Value::as_str), Some("EN"));
        });
    }

    #[test]
    fn test_pick_preferred_identifier_no_candidate() {
        block_on(async {
        let recs = partner_recs();
        let winner = call(&recs, "_pick_preferred_identifier", &[v!({})]).await;
        assert!(winner.as_object().unwrap().is_empty());
        });
    }

    #[test]
    fn test_get_preferred_identifier_vals_priorities() {
        block_on(async {
        let recs = partner_recs();
        let legal = call(&recs, "_get_legal_entity_category_priority", &[]).await;
        assert_eq!(legal.get("EN").and_then(Value::as_i64), Some(0));
        assert_eq!(legal.get("VAT").and_then(Value::as_i64), Some(1));
        assert_eq!(legal.get("CN").and_then(Value::as_i64), Some(2));
        let tax = call(&recs, "_get_tax_category_priority", &[]).await;
        assert_eq!(tax.get("VAT").and_then(Value::as_i64), Some(0));
        assert_eq!(tax.len(), Some(3));
        });
    }

    #[test]
    fn test_identifier_category_helpers() {
        block_on(async {
        let recs = partner_recs();
        // FR_SIRET is an 'EN' (enterprise number): a company identifier
        let result = call(&recs, "_is_company_identifier", &[v!("FR_SIRET")]).await;
        assert_eq!(result.is_truthy(), true);
        // ... and not an individual one
        let result = call(&recs, "_is_individual_identifier", &[v!("FR_SIRET")]).await;
        assert_eq!(result.is_truthy(), false);
        // an unknown identifier falls on the company side
        let result = call(&recs, "_is_company_identifier", &[v!("NOT_A_KEY")]).await;
        assert_eq!(result.is_truthy(), true);
        // individual categories are the 'CN' ones
        assert_eq!(pi::INDIVIDUAL_CATEGORIES, &["CN"]);
        assert_eq!(pi::COMPANY_CATEGORIES, &["TIN", "VAT", "GST", "EN"]);
        });
    }

    #[test]
    fn test_get_identifier_label() {
        block_on(async {
        let recs = partner_recs();
        let label = call(&recs, "_get_identifier_label", &[v!("FR_SIRET")]).await;
        assert_eq!(label.as_str(), Some("SIRET"));
        // an unknown key gives an empty label
        let label = call(&recs, "_get_identifier_label", &[v!("NOT_A_KEY")]).await;
        assert_eq!(label.as_str(), Some(""));
        });
    }

    #[test]
    fn test_get_allowed_identifier_metadata_keys() {
        block_on(async {
        let recs = partner_recs();
        let keys = call(&recs, "_get_allowed_identifier_metadata_keys", &[]).await;
        let keys = keys.as_slice().unwrap();
        assert!(keys.iter().any(|k| k.as_str() == Some("validation_function")));
        assert!(keys.iter().any(|k| k.as_str() == Some("format")));
        assert_eq!(keys.len(), 12);
        });
    }

    #[test]
    fn test_get_all_identifiers_metadata_by_scheme() {
        block_on(async {
        let recs = partner_recs();
        let by_scheme = call(&recs, "_get_all_identifiers_metadata_by_scheme", &[]).await;
        let by_scheme = by_scheme.as_object().unwrap();
        // only entries with a scheme are indexed by scheme
        assert!(by_scheme.contains_key("9925"));
        let be = by_scheme.get("9925").unwrap();
        assert_eq!(be.get("key").and_then(Value::as_str), Some("BE_VAT"));
        assert_eq!(be.get("category").and_then(Value::as_str), Some("VAT"));
        });
    }

    #[test]
    fn test_get_all_identifiers_requires_a_record() {
        block_on(async {
        let recs = partner_recs();
        let error = recs.call("_get_all_identifiers", &[], &Object::new()).await.unwrap_err();
        assert!(error.to_string().contains("singleton"), "{error}");
        });
    }

    #[test]
    fn test_res_partner_industry_meta() {
        let industry = ResPartnerIndustry;
        assert_eq!(industry.module(), "base");
        let meta = industry.meta();
        assert_eq!(meta.name.as_deref(), Some("res.partner.industry"));
        assert_eq!(meta.description.as_deref(), Some("Industry"));
        assert_eq!(meta.order.as_deref(), Some("name, id"));
        let fields = industry.fields();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0].name, "name");
        assert!(fields[2].default.is_some());
    }
}
