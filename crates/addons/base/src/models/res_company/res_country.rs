//! Port of `odoo/addons/base/models/res_country.py` (unit base-res-company).

use std::sync::LazyLock;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::{Domain, NEGATIVE_CONDITION_OPERATORS};
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// Module-level constants (res_country.py:12-49).
// ---------------------------------------------------------------------------

/// `_cached_data_fields` (res_country.py:58): the fields the stable cache of
/// the `CachedModel` keeps for every country.
pub const CACHED_DATA_FIELDS: &[&str] = &["code", "currency_id", "phone_code"];

/// `FLAG_MAPPING` (res_country.py:12): country codes whose flag file lives
/// under another country's flag.
pub const FLAG_MAPPING: &[(&str, &str)] =
    &[("GF", "fr"), ("BV", "no"), ("BQ", "nl"), ("GP", "fr"), ("HM", "au"), ("YT", "fr"), ("RE", "fr"), ("MF", "fr"), ("UM", "us")];

/// `NO_FLAG_COUNTRIES` (res_country.py:24): countries without a dedicated flag.
pub const NO_FLAG_COUNTRIES: &[&str] = &[
    "AQ", // Antarctica
    "SJ", // Svalbard + Jan Mayen : separate jurisdictions : no dedicated flag
    "XI", // Nothern Ireland
];

/// `EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES` (res_country.py:30). Python holds a
/// `set`; the port keeps the codes as written there (membership is a scan).
pub const EUROPEAN_ECONOMIC_AREA_COUNTRY_CODES: &[&str] = &[
    // EU Member States
    "AT", "BE", "BG", "HR", "CY", "CZ", "DK", "EE", "FI", "FR", "DE", "GR", "HU", "IE", "IT", "LV", "LT", "LU", "MT",
    "NL", "PL", "PT", "RO", "SK", "SI", "ES", "SE",
    // EFTA Countries in the EEA
    "IS", "LI", "NO",
];

/// `FR_AND_OVERSEAS_TERRITORIES` (res_country.py:40): France and its overseas
/// territories (DOM-TOM/DROM-COM).
pub const FR_AND_OVERSEAS_TERRITORIES: &[&str] =
    &["FR", "BL", "GF", "GP", "MF", "MQ", "NC", "PF", "PM", "RE", "TF", "WF", "YT"];

/// `SEPA_COUNTRIES` (res_country.py:44). Python holds a list.
pub const SEPA_COUNTRIES: &[&str] = &[
    "AD", "AT", "AX", "BE", "BG", "BL", "CH", "CY", "CZ", "DE", "DK", "EE", "ES", "FI", "FR", "UK", "GF", "GG", "GI",
    "GP", "GR", "HR", "HU", "IE", "IM", "IS", "IT", "JE", "LI", "LT", "LU", "LV", "MC", "MF", "MQ", "MT", "NL", "NO",
    "PL", "PM", "PT", "RE", "RO", "SE", "SI", "SK", "SM", "VA", "YT",
];

// ---------------------------------------------------------------------------
// Shared helpers of this file.
// ---------------------------------------------------------------------------

/// The value of a dispatched call (an `internal` error for the other shapes),
/// like the `models_write.rs` idiom of the ORM.
fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// The `%(key)s` keys of an address format -- the
/// `re.findall(r'\((.+?)\)', address_format)` of `get_address_fields`
/// (res_country.py:166), as a pure function.
pub fn address_format_keys(address_format: &str) -> Value {
    static ADDRESS_FIELDS_RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\((.+?)\)").unwrap());
    Value::from_vec(
        ADDRESS_FIELDS_RE
            .captures_iter(address_format)
            .filter_map(|captures| captures.get(1).map(|group| Value::from(group.as_str())))
            .collect::<Vec<_>>(),
    )
}

/// Whether `format % {key: 1 for key in address_fields}` would succeed -- the
/// check of `_check_address_format` (res_country.py:183). Python raises
/// `ValueError` for an incomplete format (`%(street`, a trailing `%`) or an
/// unsupported conversion character, and `KeyError` for an unknown mapping
/// key; the constraint catches both. A bare conversion (`%s`) formats the
/// whole mapping and is accepted by Python.
pub fn address_format_keys_are_valid(format: &str, address_fields: &[String]) -> bool {
    const CONVERSIONS: &str = "diouxXeEfFgGcrsa";
    let mut chars = format.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            continue;
        }
        match chars.peek() {
            // `%%`: a literal percent sign
            Some('%') => {
                chars.next();
            }
            // `%(key)s`: a mapping lookup
            Some('(') => {
                chars.next();
                let mut key = String::new();
                let mut closed = false;
                for ch in chars.by_ref() {
                    if ch == ')' {
                        closed = true;
                        break;
                    }
                    key.push(ch);
                }
                // `ValueError`: incomplete format key
                if !closed {
                    return false;
                }
                // the conversion character after `)` (`ValueError` when absent
                // or not a conversion character)
                let Some(conversion) = chars.next() else { return false };
                if !CONVERSIONS.contains(conversion) {
                    return false;
                }
                // `KeyError`: unknown mapping key
                if !address_fields.iter().any(|field| field == &key) {
                    return false;
                }
            }
            // a bare conversion like `%s`: Python formats the mapping itself
            Some(_) => {
                chars.next();
            }
            // `ValueError`: incomplete format (a trailing `%`)
            None => return false,
        }
    }
    true
}

/// The flag URL of a country code -- the body of `_compute_image_url`
/// (res_country.py:169-175) for one country; `None` for the falsy codes and
/// the countries of `NO_FLAG_COUNTRIES`.
pub fn flag_image_url(code: Option<&str>) -> Option<String> {
    let code = code?;
    if code.is_empty() || NO_FLAG_COUNTRIES.contains(&code) {
        return None;
    }
    let name = match FLAG_MAPPING.iter().find(|(key, _)| *key == code).map(|(_, name)| *name) {
        Some(name) => name.to_string(),
        None => code.to_lowercase(),
    };
    Some(format!("/base/static/img/country_flags/{name}.png"))
}

/// The body of `_get_name_search_domain(name, operator)`
/// (res_country_state.py:281-289), as a pure function: the domain of the
/// `Name (Code)` pattern of a state, or `Domain.FALSE` when the name does not
/// carry the pattern.
pub fn name_search_domain(name: &str, operator: &str) -> OdooResult<Domain> {
    static NAME_COUNTRY_RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"\A(?<name>.+)\((?<country>.+)\)\z").unwrap());
    if let Some(captures) = NAME_COUNTRY_RE.captures(name) {
        let name_part = captures.name("name").map(|m| m.as_str().trim()).unwrap_or_default();
        let country = captures.name("country").map(|m| m.as_str().trim()).unwrap_or_default();
        // Python: `Domain([('name', operator, ...), '|', ('country_id.name', 'ilike', ...),
        // ('country_id.code', '=', ...)])`
        return Ok(Domain::condition("name", operator, Value::from(name_part)).and_(
            Domain::condition("country_id.name", "ilike", Value::from(country))
                .or_(Domain::condition("country_id.code", "=", Value::from(country))),
        ));
    }
    Ok(Domain::false_())
}

// ---------------------------------------------------------------------------
// `ResCountry` (res_country.py:52).
// ---------------------------------------------------------------------------

/// `res.country` (`models.CachedModel`): a nation or territory, used for
/// addressing, tax rules (fiscal positions), and localization settings.
pub struct ResCountry;

impl ModelDef for ResCountry {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.country")
            .description("Country")
            .order("name, id")
            // Python also carries `_rec_names_search = ('name', 'code')`
            // (res_country.py:57), which `ModelMeta` has no slot for (contract
            // gap, see the status file), and `_explanation`.
            .sql_constraint(SqlConstraint::new("_name_uniq", "unique (name)", "The name of the country must be unique!"))
            .sql_constraint(SqlConstraint::new("_code_uniq", "unique (code)", "The code of the country must be unique!"))
            .sql_constraint(SqlConstraint::new(
                "_code_check",
                "check (length(code) = 2 and upper(code) = code)",
                "The code of the country must be 2 letters and uppercase.",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Country Name").required(true).translate(true),
            FieldDef::char("code").string("Country Code").size(2).required(true)
                .help("The ISO country code in two chars. \nYou can use this field for quick search."),
            FieldDef::text("address_format").string("Layout in Reports")
                .help(
                    "Display format to use for addresses belonging to this country.\n\n\
                     You can use python-style string pattern with all the fields of the address \
                     (for example, use '%(street)s' to display the field 'street') plus\n\
                     %(state_name)s: the name of the state\n\
                     %(state_code)s: the code of the state\n\
                     %(country_name)s: the name of the country\n\
                     %(country_code)s: the code of the country",
                )
                .default(v!("%(street)s\n%(street2)s\n%(city)s %(state_code)s %(zip)s\n%(country_name)s")),
            FieldDef::many2one("address_view_id", "ir.ui.view").string("Input View")
                .domain(v!([v!(["model", "=", "res.partner"]), v!(["type", "=", "form"])]))
                .help(
                    "Use this field if you want to replace the usual way to encode a complete address. \
                     Note that the address_format field is used to modify the way to display addresses \
                     (in reports for example), while this field is used to modify the input form for \
                     addresses.",
                ),
            FieldDef::many2one("currency_id", "res.currency").string("Currency"),
            FieldDef::char("image_url").compute("_compute_image_url").string("Flag").help("Url of static flag image"),
            FieldDef::integer("phone_code").string("Phone Prefix"),
            FieldDef::many2many(
                "country_group_ids",
                "res.country.group",
                "res_country_res_country_group_rel",
                "res_country_id",
                "res_country_group_id",
            )
            .string("Country Groups"),
            FieldDef::json("country_group_codes").compute("_compute_country_group_codes"),
            FieldDef::one2many("state_ids", "res.country.state", "country_id").string("States"),
            FieldDef::selection(
                "name_position",
                SelectionSpec::Static(vec![
                    ("before".into(), "Before Address".into()),
                    ("after".into(), "After Address".into()),
                ]),
            )
            .string("Customer Name Position")
            .default(v!("before"))
            .help("Determines where the customer/company name should be placed, i.e. after or before the address."),
            FieldDef::char("vat_label").string("Vat Label").translate(true).prefetch(true)
                .help("Use this field if you want to change vat label."),
            FieldDef::boolean("state_required").default(v!(false)),
            FieldDef::selection(
                "zip_applicability",
                SelectionSpec::Static(vec![
                    ("required".into(), "Required".into()),
                    ("optional".into(), "Optional".into()),
                    ("not_applicable".into(), "Not Applicable".into()),
                ]),
            )
            .string("Zip")
            .default(v!("required"))
            .required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = vec![
            Method::new("name_search", country_name_search).model(),
            Method::new("_phone_code_for", country_phone_code_for).model().ormcache("stable", &["code"]),
            Method::new("create", country_create).create_multi(),
            Method::new("write", country_write),
            Method::new("get_address_fields", country_get_address_fields),
            Method::new("_compute_image_url", country_compute_image_url).depends(&["code"]),
            Method::new("_check_address_format", country_check_address_format).constrains(&["address_format"]),
            Method::new("_compute_country_group_codes", country_compute_country_group_codes).depends(&["country_group_ids"]),
        ];
        // `ResCountry(models.CachedModel)`: the methods inherited from
        // `CachedModel` (`_cached_data`, `_fetch_field`, `exists`, `get_all`).
        methods.extend(odoo_orm::models_cached::cached_model_methods());
        methods
    }
}

method! {
    /// `name_search(self, name='', domain=None, operator='ilike', limit=100)`
    /// (res_country.py:122, `@api.model`): search by the two-letter code
    /// first.
    pub async fn country_name_search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let mut limit: Option<i64> = p.get("limit", Some(100))?;
        p.done()?;
        let mut result: Vec<Value> = Vec::new();
        // Python: `Domain(domain or Domain.TRUE)`
        let mut domain = match domain.as_ref() {
            Some(domain) if domain.is_truthy() => Domain::new(domain)?,
            _ => Domain::true_(),
        };
        // first search by code
        if !NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) && !name.is_empty() && name.chars().count() == 2 {
            let leaf = Domain::leaf(&v!("code"), &Value::from(operator.as_str()), &Value::from(name.as_str()))?;
            let leaf_domain = domain.clone().and_(leaf);
            let countries = recs
                .search_fetch(&Value::from_vec(leaf_domain.iter_legacy()), Some(&["display_name"]), 0, limit, None)
                .await?;
            let countries = countries.sudo(true);
            for country in countries.iter() {
                result.push(Value::from_vec(vec![country.id()?.to_value(), country.get("display_name").await?]));
            }
            let ids = countries.ids().iter().map(Id::to_value).collect::<Vec<_>>();
            domain = domain.and_(Domain::condition("id", "not in", Value::from_vec(ids)));
            if let Some(limit) = limit.as_mut() {
                *limit -= countries.len() as i64;
                if *limit <= 0 {
                    return Ok(Ret::Value(Value::from_vec(result)));
                }
            }
        }
        // normal search
        let super_args = vec![
            Value::from(name.as_str()),
            Value::from_vec(domain.iter_legacy()),
            Value::from(operator.as_str()),
            limit.map(Value::Int).unwrap_or(null),
        ];
        let rest = cx.call_super(recs, &super_args, kwargs).await?;
        if let Ret::Value(pairs) = rest {
            if let Some(items) = pairs.as_slice() {
                result.extend(items.iter().cloned());
            }
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_phone_code_for(self, code)` (res_country.py:140, `@api.model`,
    /// `@api.ormcache('code', cache='stable')`): the phone prefix of a country
    /// code, from the stable cache of the model.
    pub async fn country_phone_code_for(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let code: String = p.get("code", String::new())?;
        p.done()?;
        let data = ret_value(recs.call("_cached_data", &[], &Object::new()).await?, "_cached_data")?;
        let codes = data.get("code").and_then(Value::as_slice).unwrap_or_default();
        let phone_codes = data.get("phone_code").and_then(Value::as_slice).unwrap_or_default();
        for (country_code, phone_code) in codes.iter().zip(phone_codes) {
            if country_code.as_str() == Some(code.as_str()) {
                return Ok(Ret::Value(phone_code.clone()));
            }
        }
        Ok(Ret::Value(Value::Bool(false)))
    }
}

method! {
    /// `create(self, vals_list)` (res_country.py:148, `@api.model_create_multi`).
    pub async fn country_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        for vals in vals_list.iter_mut() {
            if vals.get("code").is_some_and(|value| value.is_truthy()) {
                if let Some(object) = vals.as_object_mut() {
                    let code = object.get("code").and_then(Value::as_str).unwrap_or_default().to_uppercase();
                    object.insert("code".to_string(), Value::from(code));
                }
            }
        }
        // Python mutates the caller's dicts; the port passes the mutated
        // copies on to `super()` (see the status file)
        cx.call_super(recs, &[Value::from_vec(vals_list)], kwargs).await
    }
}

method! {
    /// `write(self, vals)` (res_country.py:154).
    pub async fn country_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        if vals.get("code").is_some_and(|value| value.is_truthy()) {
            let code = vals.get("code").and_then(Value::as_str).unwrap_or_default().to_uppercase();
            vals.insert("code".to_string(), Value::from(code));
        }
        let has_address_view_id = vals.contains_key("address_view_id");
        let res = cx.call_super(recs, &[Value::Object(vals)], kwargs).await?;
        if has_address_view_id {
            // Changing the address view of the company must invalidate the view
            // cached for res.partner because of _view_get_address
            recs.env().transaction().invalidate_ormcache("templates");
        }
        Ok(res)
    }
}

method! {
    /// `get_address_fields(self)` (res_country.py:164): the `%(field)s`
    /// placeholders of the address format.
    pub async fn country_get_address_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let address_format = recs.get("address_format").await?;
        Ok(Ret::Value(address_format_keys(address_format.as_str().unwrap_or_default())))
    }
}

method! {
    /// `_compute_image_url(self)` (res_country.py:169, `@api.depends('code')`).
    pub async fn country_compute_image_url(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for country in recs.iter() {
            let value = match flag_image_url(country.get("code").await?.as_str()) {
                Some(url) => Value::from(url),
                None => Value::Bool(false),
            };
            country.set("image_url", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_address_format(self)` (res_country.py:178,
    /// `@api.constrains('address_format')`).
    pub async fn country_check_address_format(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let address_format = record.get("address_format").await?;
            // Python: `if record.address_format:`
            let Some(format) = address_format.as_str().filter(|format| !format.is_empty()) else { continue };
            let formatting = ret_value(
                recs.model("res.partner").call("_formatting_address_fields", &[], &Object::new()).await?,
                "_formatting_address_fields",
            )?;
            let mut address_fields: Vec<String> = formatting
                .as_slice()
                .unwrap_or_default()
                .iter()
                .filter_map(|value| value.as_str().map(str::to_string))
                .collect();
            address_fields.extend(
                ["state_code", "state_name", "country_code", "country_name", "parent_name"]
                    .iter()
                    .map(|name| name.to_string()),
            );
            // Python: `record.address_format % {i: 1 for i in address_fields}`,
            // catching `(ValueError, KeyError)`
            if !address_format_keys_are_valid(format, &address_fields) {
                return Err(OdooError::user("The layout contains an invalid format key"));
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_country_group_codes(self)` (res_country.py:188,
    /// `@api.depends('country_group_ids')`).
    ///
    /// If a country has no associated country groups, assign [''] to
    /// country_group_codes. This prevents storing [] as False, which helps
    /// avoid iteration over a False value and maintains a valid structure.
    pub async fn country_compute_country_group_codes(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for country in recs.iter() {
            let groups = country.mapped_recs("country_group_ids").await?;
            let mut codes = Vec::new();
            for group in groups.iter() {
                let code = group.get("code").await?;
                if code.is_truthy() {
                    codes.push(code);
                }
            }
            let value = if codes.is_empty() { v!([v!("")]) } else { Value::from_vec(codes) };
            country.set("country_group_codes", value).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// `ResCountryGroup` (res_country.py:197).
// ---------------------------------------------------------------------------

/// `res.country.group` (`models.Model`): a group of countries.
pub struct ResCountryGroup;

impl ModelDef for ResCountryGroup {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.country.group")
            .description("Country Group")
            .sql_constraint(SqlConstraint::new("_check_code_uniq", "unique(code)", "The country group code must be unique!"))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").required(true).translate(true),
            FieldDef::char("code").string("Code"),
            FieldDef::many2many(
                "country_ids",
                "res.country",
                "res_country_res_country_group_rel",
                "res_country_group_id",
                "res_country_id",
            )
            .string("Countries"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_sanitize_vals", group_sanitize_vals),
            Method::new("create", group_create).create_multi(),
            Method::new("write", group_write),
        ]
    }
}

method! {
    /// `_sanitize_vals(self, vals)` (res_country_group.py:211): uppercase the
    /// country group codes.
    pub async fn group_sanitize_vals(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // Python: `if code := vals.get('code'):`
        if vals.get("code").is_some_and(|value| value.is_truthy()) {
            let code = vals.get("code").and_then(Value::as_str).unwrap_or_default().to_uppercase();
            vals.insert("code".to_string(), Value::from(code));
        }
        Ok(Ret::Value(Value::Object(vals)))
    }
}

method! {
    /// `create(self, vals_list)` (res_country_group.py:217,
    /// `@api.model_create_multi`).
    pub async fn group_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut sanitized = Vec::with_capacity(vals_list.len());
        for vals in &vals_list {
            sanitized.push(ret_value(recs.call("_sanitize_vals", &[vals.clone()], &Object::new()).await?, "_sanitize_vals")?);
        }
        cx.call_super(recs, &[Value::from_vec(sanitized)], kwargs).await
    }
}

method! {
    /// `write(self, vals)` (res_country_group.py:220).
    pub async fn group_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `super().write(self._sanitize_vals(vals))`
        let sanitized = ret_value(recs.call("_sanitize_vals", args, kwargs).await?, "_sanitize_vals")?;
        cx.call_super(recs, &[sanitized], kwargs).await
    }
}

// ---------------------------------------------------------------------------
// `ResCountryState` (res_country.py:224).
// ---------------------------------------------------------------------------

/// `res.country.state` (`models.Model`): a sub-division of a country, such as
/// a state, province, or region.
pub struct ResCountryState;

impl ModelDef for ResCountryState {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.country.state")
            .description("Country state")
            .order("code, id")
            // Python also carries `_rec_names_search = ('name', 'code')`
            // (res_country_state.py:229), which `ModelMeta` has no slot for
            // (contract gap, see the status file), and `_explanation`.
            .sql_constraint(SqlConstraint::new(
                "_name_code_uniq",
                "unique(country_id, code)",
                "The code of the state must be unique by country!",
            ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("country_id", "res.country").string("Country").required(true).index(true),
            FieldDef::char("name").string("State Name").required(true)
                .help("Administrative divisions of a country. E.g. Fed. State, Department, Canton"),
            FieldDef::char("code").string("State Code").help("The state code.").required(true),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("name_search", state_name_search).model(),
            Method::new("_search_display_name", state_search_display_name).model(),
            Method::new("_get_name_search_domain", state_get_name_search_domain),
            Method::new("_compute_display_name", state_compute_display_name)
                .depends(&["country_id"])
                .depends_context(&["formatted_display_name"]),
        ]
    }
}

method! {
    /// `name_search(self, name='', domain=None, operator='ilike', limit=100)`
    /// (res_country_state.py:242, `@api.model`): search by the code first, and
    /// accept the `in` operator (see odoo/addons/base/tests/test_res_country.py).
    pub async fn state_name_search(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: Value = p.get("name", null)?;
        let domain: Option<Value> = p.opt("domain")?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        let mut limit: Option<i64> = p.get("limit", Some(100))?;
        p.done()?;
        let mut result: Vec<Value> = Vec::new();
        let mut domain = match domain.as_ref() {
            Some(domain) if domain.is_truthy() => Domain::new(domain)?,
            _ => Domain::true_(),
        };
        // accepting 'in' as operator (see odoo/addons/base/tests/test_res_country.py)
        if operator == "in" {
            let limit = limit.get_or_insert(100); // force a limit
            for item in name.as_slice().unwrap_or_default() {
                let item_name = item.to_string();
                let rest = recs
                    .call(
                        "name_search",
                        &[
                            Value::from(item_name),
                            Value::from_vec(domain.iter_legacy()),
                            v!("="),
                            Value::from(*limit - result.len() as i64),
                        ],
                        &Object::new(),
                    )
                    .await?;
                if let Ret::Value(pairs) = rest {
                    if let Some(items) = pairs.as_slice() {
                        result.extend(items.iter().cloned());
                    }
                }
                if result.len() as i64 == *limit {
                    break;
                }
            }
            return Ok(Ret::Value(Value::from_vec(result)));
        }
        let name_str = name.as_str().unwrap_or_default().to_string();
        // first search by code (with =like)
        if !NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) && name.is_truthy() {
            let leaf = Domain::leaf(&v!("code"), &v!("=like"), &Value::from(name_str.as_str()))?;
            let leaf_domain = domain.clone().and_(leaf);
            let states = recs
                .search_fetch(&Value::from_vec(leaf_domain.iter_legacy()), Some(&["display_name"]), 0, limit, None)
                .await?;
            let states = states.sudo(true);
            for state in states.iter() {
                result.push(Value::from_vec(vec![state.id()?.to_value(), state.get("display_name").await?]));
            }
            let ids = states.ids().iter().map(Id::to_value).collect::<Vec<_>>();
            domain = domain.and_(Domain::condition("id", "not in", Value::from_vec(ids)));
            if let Some(limit) = limit.as_mut() {
                *limit -= states.len() as i64;
                if *limit <= 0 {
                    return Ok(Ret::Value(Value::from_vec(result)));
                }
            }
        }
        // normal search
        let super_args =
            vec![Value::from(name_str.as_str()), Value::from_vec(domain.iter_legacy()), Value::from(operator.as_str()), limit.map(Value::Int).unwrap_or(null)];
        let rest = cx.call_super(recs, &super_args, kwargs).await?;
        if let Ret::Value(pairs) = rest {
            if let Some(items) = pairs.as_slice() {
                result.extend(items.iter().cloned());
            }
        }
        Ok(Ret::Value(Value::from_vec(result)))
    }
}

method! {
    /// `_search_display_name(self, operator, value)` (res_country_state.py:268,
    /// `@api.model`): also match the `Name (Code)` pattern, and restrict to the
    /// `country_id` of the context.
    pub async fn state_search_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", "ilike".to_string())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        let rest = cx.call_super(recs, args, kwargs).await?;
        let mut domain = Domain::new(&ret_value(rest, "_search_display_name")?)?;
        if value.is_truthy() && !NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            if operator == "ilike" || operator == "=" {
                domain = domain.or_(name_search_domain(&value.to_string(), &operator)?);
            } else if operator == "in" {
                let ors = value
                    .as_slice()
                    .unwrap_or_default()
                    .iter()
                    .map(|name| name_search_domain(&name.to_string(), "="))
                    .collect::<OdooResult<Vec<_>>>()?;
                domain = domain.or_(Domain::or_all(ors));
            }
        }
        // Python: `if country_id := self.env.context.get('country_id'):`
        if let Some(country_id) = recs.env().context().get("country_id").filter(|value| value.is_truthy()) {
            domain = domain.and_(Domain::condition("country_id", "=", country_id.clone()));
        }
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `_get_name_search_domain(self, name, operator)` (res_country_state.py:281).
    pub async fn state_get_name_search_domain(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        let operator: String = p.get("operator", "ilike".to_string())?;
        p.done()?;
        Ok(Ret::Value(Value::from_vec(name_search_domain(&name, &operator)?.iter_legacy())))
    }
}

method! {
    /// `_compute_display_name(self)` (res_country_state.py:293,
    /// `@api.depends('country_id')`,
    /// `@api.depends_context('formatted_display_name')`).
    pub async fn state_compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let formatted = recs.env().context().get("formatted_display_name").is_some_and(|value| value.is_truthy());
        for record in recs.iter() {
            let name = record.get("name").await?.to_string();
            let code = record.recs("country_id").await?.get("code").await?.to_string();
            let display_name = if formatted {
                format!("{name} \t --{code}--")
            } else {
                format!("{name} ({code})")
            };
            record.set("display_name", display_name).await?;
        }
        Ok(Ret::None)
    }
}
