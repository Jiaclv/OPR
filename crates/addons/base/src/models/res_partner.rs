//! Port of `odoo/addons/base/models/res_partner.py` lines 132-1399
//! (unit base-res-partner).
//!
//! This file holds the module-level helpers the Python file declares at the
//! top (lines 1-131 constants that this part needs), the `FormatVatLabelMixin`
//! and `FormatAddressMixin` abstract models, `ResPartnerCategory`, and the
//! *defining* `ModelDef` of `ResPartner` (its fields plus the methods whose
//! `def` lies in lines 132-1399). The methods defined in lines 1400-2492
//! belong to unit base-res-partner-2 (`res_partner_2.rs`), which registers
//! them on the same model through `ModelMeta::extending`.
//!
//! Submodules, by theme (Python order is kept inside each of them):
//! - [`compute`]: the compute / constrains / onchange methods;
//! - [`sync`]: the commercial-fields and address synchronization family;
//! - [`crud`]: `default_get`, `write`, `create`, `name_create`, ...;
//! - [`address`]: the address formatting and `_display_address` family.

use std::sync::{Arc, LazyLock};

use odoo::prelude::*;
use odoo_orm::method;
use odoo_tools::date_utils::all_timezones;

use odoo_orm::addon::ModelDef;
use odoo_orm::fields::{FieldDef, IndexSpec, SelectionSpec};
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;

// The submodules carry explicit `#[path]` attributes: the unit crate includes
// this file through a `#[path]` on `mod res_partner`, which makes implicit
// submodule resolution look next to the including file instead of next to
// this one. With the explicit paths, both the unit crate and the real crate
// (`src/models.rs` doing a plain `pub mod res_partner;`) resolve the same
// files.
#[path = "res_partner/address.rs"]
mod address;
#[path = "res_partner/compute.rs"]
mod compute;
#[path = "res_partner/crud.rs"]
mod crud;
#[path = "res_partner/sync.rs"]
mod sync;

// The method implementations of the submodules, for `methods()` below.
use crud::*;
use compute::*;
use address::*;
use sync::*;

// ---------------------------------------------------------------------------
// Module-level constants and helpers (res_partner.py:1-139).
// ---------------------------------------------------------------------------

/// `ADDRESS_FIELDS` (res_partner.py:46): the address fields synced between a
/// contact and its parent.
pub const ADDRESS_FIELDS: &[&str] = &["street", "street2", "zip", "city", "state_id", "country_id"];

/// `EU_EXTRA_VAT_CODES` (res_partner.py:49): country codes that use another
/// prefix in the VAT number (`frozendict` in Python). The inverse table
/// `EU_EXTRA_VAT_CODES_INV` belongs to unit base-res-partner-2.
pub static EU_EXTRA_VAT_CODES: &[(&str, &str)] = &[("GR", "EL"), ("GB", "XI")];

/// `EU_EXTRA_VAT_CODES.get(code)`.
pub(crate) fn eu_extra_vat_code(code: &str) -> Option<&'static str> {
    EU_EXTRA_VAT_CODES.iter().find(|(key, _)| *key == code).map(|(_, value)| *value)
}

/// The `%(name)s` placeholders of an address format line (Python string
/// formatting of a `defaultdict(str)`), as Python's `%` operator would
/// substitute them. Missing keys render as the empty string, exactly like the
/// `defaultdict(str, {...})` used by `_prepare_display_address`.
///
/// Used by [`address::format_display_address`] and unit-tested.
pub(crate) fn interpolate_address_format(address_format: &str, args: &Object) -> String {
    static PLACEHOLDER_RE: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"%\((\w+)\)s|%%").unwrap());
    PLACEHOLDER_RE
        .replace_all(address_format, |caps: &regex::Captures| {
            match caps.get(1) {
                // `%(key)s`: the value as `str(value)`, "" when absent
                Some(key) => args
                    .get(key.as_str())
                    .map(Value::to_string)
                    .unwrap_or_default(),
                // `%%`: a literal percent sign
                None => "%".to_string(),
            }
        })
        .into_owned()
}

/// `urls.url_parse(website)` for the parts `_clean_website` uses
/// (scheme/netloc/path), following werkzeug's split of a URL without scheme:
/// everything up to the first `/` of the rest is the path when there is no
/// scheme, and the netloc is empty (Python `url.netloc == ''`).
pub(crate) struct ParsedUrl {
    pub(crate) scheme: String,
    pub(crate) netloc: String,
    pub(crate) path: String,
}

impl ParsedUrl {
    /// werkzeug's `urls.url_parse`: split `scheme://` first (only `://`
    /// introduces a scheme), then the authority up to the first `/`, `?` or
    /// `#` of the rest.
    pub(crate) fn parse(url: &str) -> ParsedUrl {
        let (scheme, rest) = match url.split_once("://") {
            Some((scheme, rest)) => (scheme.to_string(), rest.to_string()),
            // Python: a relative URL has no scheme and no netloc
            None => (String::new(), url.to_string()),
        };
        if scheme.is_empty() {
            return ParsedUrl { scheme, netloc: String::new(), path: rest };
        }
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (netloc, path) = rest.split_at(end);
        ParsedUrl { scheme, netloc: netloc.to_string(), path: path.to_string() }
    }

    /// `url.replace(**changes).to_url()`: rebuild the URL from the parts
    /// (werkzeug keeps query and fragment out of the parts `_clean_website`
    /// touches -- a scheme-less URL has none).
    pub(crate) fn to_url(&self) -> String {
        let mut url = String::new();
        if !self.scheme.is_empty() {
            url.push_str(&self.scheme);
            url.push_str("://");
        }
        url.push_str(&self.netloc);
        url.push_str(&self.path);
        url
    }
}

/// The timezones of `fields.Selection(_tzs, ...)` (res_partner.py:137): every
/// timezone of `odoo.tools.date_utils.all_timezones`, sorted, with the POSIX
/// `Etc/*` entries moved at the end (see bug 1086728).
pub static _TZS: LazyLock<Vec<(String, String)>> = LazyLock::new(|| {
    let mut tzs: Vec<String> = all_timezones().to_vec();
    tzs.sort_by_key(|tz| {
        // Python: `tz if not tz.startswith('Etc/') else '_'`
        if tz.starts_with("Etc/") { "_".to_string() } else { tz.clone() }
    });
    tzs.into_iter().map(|tz| (tz.clone(), tz)).collect()
});

/// `_tz_get(self)` (res_partner.py:138): the selection list of `_tzs`.
/// The Python function is a module-level helper imported by several addons;
/// the port exposes it as a free function of this module.
pub fn _tz_get() -> Vec<(String, String)> {
    _TZS.clone()
}

method! {
    /// `_lang_get(self)` (res_partner.py:131): the installed languages. The
    /// Python module-level function is the `selection` callable of the
    /// `lang` field; the port registers it as a model method, which is what
    /// `SelectionSpec::Method` resolves.
    pub async fn _lang_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `return self.env['res.lang'].get_installed()`
        let installed = recs.model("res.lang").call("get_installed", &[], &Object::new()).await?;
        match installed {
            Ret::Value(value) => Ok(Ret::Value(value)),
            Ret::Records(records) => {
                // Python: a list of (code, name) pairs; a recordset result
                // becomes its ids (contract §13)
                Ok(Ret::Value(Value::Tuple(records.ids().iter().map(Id::to_value).collect())))
            }
            Ret::None => Ok(Ret::Value(v!([]))),
        }
    }
}

/// `random.randint(1, 11)` for `ResPartnerCategory._get_default_color`. The
/// `rand` crate is not a dependency of this unit; a xorshift generator seeded
/// from the clock and the stack address stands in (this is a UI color, not
/// security-sensitive data -- see the status file).
fn randint_1_11() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E3779B97F4A7C15)
        ^ (&randint_1_11 as *const _ as usize as u64);
    seed ^= seed << 13;
    seed ^= seed >> 7;
    seed ^= seed << 17;
    (seed % 11 + 1) as i64
}

// ---------------------------------------------------------------------------
// `FormatVatLabelMixin` (res_partner.py:142-151).
// ---------------------------------------------------------------------------

/// `format.vat.label.mixin` (`models.AbstractModel`): overrides `fields_get`
/// to change the label of the `vat` field to the country-specific one.
pub struct FormatVatLabelMixin;

impl ModelDef for FormatVatLabelMixin {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("format.vat.label.mixin")
            .abstract_()
            .description("Country Specific VAT Label")
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("fields_get", fields_get).model()]
    }
}

method! {
    /// `fields_get(self, allfields=None, attributes=None)`
    /// (res_partner.py:147): relabel the `vat` field with the country-specific
    /// label of the company.
    async fn fields_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let allfields: Option<Vec<String>> = p.opt("allfields")?;
        let attributes: Option<Vec<String>> = p.opt("attributes")?;
        p.done()?;
        let super_kwargs = vals! {
            "allfields": allfields.as_ref().map(|f| Value::from_vec(f.iter().map(Value::from))),
            "attributes": attributes.as_ref().map(|a| Value::from_vec(a.iter().map(Value::from))),
        };
        let res = cx.call_super(recs, &[], &super_kwargs).await?;
        let Ret::Value(mut res_value) = res else {
            return Err(OdooError::internal("fields_get did not return a dict"));
        };
        // `if attributes and 'string' in attributes and 'vat' in res:`
        let relabel = attributes.as_ref().is_some_and(|attributes| {
            !attributes.is_empty() && attributes.iter().any(|attr| attr == "string")
        }) && res_value.get("vat").is_some();
        if relabel {
            let company = recs.env().company().await?;
            let country = company.recs("country_id").await?;
            let vat_label = country.get("vat_label").await?;
            let string = if vat_label.is_truthy() { vat_label } else { v!("Tax ID") };
            if let Some(vat) = res_value.as_object_mut().and_then(|res| res.get_mut("vat")) {
                if let Some(vat) = vat.as_object_mut() {
                    vat.insert("string".to_string(), string);
                }
            }
        }
        Ok(Ret::Value(res_value))
    }
}

// ---------------------------------------------------------------------------
// `FormatAddressMixin` (res_partner.py:154-229).
// ---------------------------------------------------------------------------

/// `format.address.mixin` (`models.AbstractModel`): renders the address block
/// of form views according to the address format of the company's country.
pub struct FormatAddressMixin;

impl ModelDef for FormatAddressMixin {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("format.address.mixin").abstract_().description("Address Format")
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_extract_fields_from_address", _extract_fields_from_address),
            Method::new("_view_get_address", _view_get_address),
            Method::new("_get_view_cache_key", _get_view_cache_key).model(),
            Method::new("_get_view", _get_view).model(),
        ]
    }
}

method! {
    /// `_extract_fields_from_address(self, address_line)` (res_partner.py:158).
    ///
    /// Extract keys from the address line.
    /// For example, if the address line is "zip: %(zip)s, city: %(city)s.",
    /// this method will return ['zip', 'city'].
    async fn _extract_fields_from_address(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let address_line: String = p.get("address_line", String::new())?;
        p.done()?;
        Ok(Ret::Value(extract_fields_from_address(&address_line)))
    }
}

/// The body of `_extract_fields_from_address`, as a pure function (the mixin
/// method only binds the argument). The fields are kept in the order of their
/// first occurrence in the line (Python `sorted(..., key=address_line.index)`).
pub(crate) fn extract_fields_from_address(address_line: &str) -> Value {
    let mut fields: Vec<&str> = Vec::new();
    for field in ADDRESS_FIELDS.iter().chain(["state_code", "state_name"].iter()) {
        let placeholder = format!("%({field})s");
        if address_line.contains(&placeholder) {
            fields.push(field);
        }
    }
    // `sorted(..., key=address_line.index)`: the index of the first
    // occurrence, which is already the collection order above
    fields.sort_by_key(|field| address_line.find(&format!("%({field})s")).unwrap_or(usize::MAX));
    Value::from_vec(fields.iter().map(|field| Value::from(*field)))
}

method! {
    /// `_view_get_address(self, arch)` (res_partner.py:167): reorder the
    /// address fields of the form view according to the address format of the
    /// company's country.
    async fn _view_get_address(_recs: &Records, _args: &[Value], _kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // The body walks the view architecture with lxml (`arch.xpath(...,
        // `address_node.getparent().replace(...)`, `previous_field.addnext(...)`)
        // and calls `Partner._get_view` / `ir.ui.view.postprocess_and_fields`.
        todo!("TODO(port): res_partner.py:167 needs the view-architecture DOM (lxml) and ir.ui.view._get_view / postprocess_and_fields (unit base-ir-ui-view)")
    }
}

method! {
    /// `_get_view_cache_key(self, view_id=None, view_type='form', **options)`
    /// (res_partner.py:216).
    ///
    /// The override of _get_view, using _view_get_address,
    /// changing the architecture according to the address view of the company,
    /// makes the view cache dependent on the company.
    /// Different companies could use each a different address view
    async fn _get_view_cache_key(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        // `**options` are forwarded to the super call untouched
        let _options = p_options(args, kwargs);
        let key = cx.call_super(recs, args, kwargs).await?;
        let company = recs.env().company().await?;
        let no_address_format = recs.env().context().get("no_address_format").cloned().unwrap_or(Value::Null);
        let Ret::Value(key) = key else {
            return Err(OdooError::internal("_get_view_cache_key did not return a tuple"));
        };
        let mut items = key.as_slice().map(<[Value]>::to_vec).unwrap_or_default();
        // Python: `key + (self.env.company, self.env.context.get('no_address_format'))`;
        // a recordset cannot travel inside a `Value` (contract §13), the port
        // appends the company ids instead of the recordset itself
        items.push(Value::Tuple(company.ids().iter().map(Id::to_value).collect()));
        items.push(no_address_format);
        Ok(Ret::Value(Value::Tuple(items)))
    }
}

/// The unconsumed `**options` of a view method: every keyword argument that is
/// not one of the declared parameters (`view_id`, `view_type`).
fn p_options(args: &[Value], kwargs: &Object) -> Object {
    let mut options = Object::new();
    for (key, value) in kwargs {
        if key != "view_id" && key != "view_type" {
            options.insert(key.clone(), value.clone());
        }
    }
    // positional arguments beyond view_id/view_type belong to **options too
    if args.len() > 2 {
        for (index, value) in args[2..].iter().enumerate() {
            options.insert(format!("arg{index}"), value.clone());
        }
    }
    options
}

method! {
    /// `_get_view(self, view_id=None, view_type='form', **options)`
    /// (res_partner.py:225): post-process the architecture of form views with
    /// `_view_get_address`.
    async fn _get_view(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let view_id: Option<Value> = p_opt_at(args, kwargs, "view_id", 0);
        let view_type: String = match kwargs.get("view_type") {
            Some(value) => value.to_string(),
            None => args.first().and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| "form".to_string()),
        };
        let _ = (&view_id, &view_type);
        // `arch, view = super()._get_view(view_id, view_type, **options)`; the
        // shapes of the arch (an lxml element) and of the view record in the
        // result are defined by ir.ui.view (unit base-ir-ui-view)
        todo!("TODO(port): res_partner.py:225 needs the arch/view shapes of ir.ui.view._get_view (unit base-ir-ui-view)")
    }
}

/// The optional value of parameter ``name``: by keyword when present, else the
/// positional argument at ``position``.
fn p_opt_at(args: &[Value], kwargs: &Object, name: &str, position: usize) -> Option<Value> {
    if let Some(value) = kwargs.get(name) {
        return if value.is_null() { None } else { Some(value.clone()) };
    }
    args.get(position).filter(|value| !value.is_null()).cloned()
}

// ---------------------------------------------------------------------------
// `ResPartnerCategory` (res_partner.py:232-269).
// ---------------------------------------------------------------------------

/// `res.partner.category` (`models.Model`): the partner tags.
pub struct ResPartnerCategory;

impl ModelDef for ResPartnerCategory {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("res.partner.category")
            .description("Partner Tag")
            .order("name, id")
            .parent_store()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").string("Name").required(true).translate(true),
            FieldDef::integer("color").string("Color").default("_get_default_color"),
            FieldDef::many2one("parent_id", "res.partner.category").string("Category").index(true).ondelete("cascade"),
            FieldDef::one2many("child_ids", "res.partner.category", "parent_id").string("Child Tags"),
            FieldDef::boolean("active")
                .default(v!(true))
                .help("The active field allows you to hide the category without removing it."),
            FieldDef::char("parent_path").index(true),
            // Python leaves the relation implicit: '%s_%s_rel' of the sorted tables
            FieldDef::many2many(
                "partner_ids",
                "res.partner",
                "res_partner_res_partner_category_rel",
                "category_id",
                "partner_id",
            )
            .string("Partners")
            .copy(false),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_get_default_color", _get_default_color),
            Method::new("_compute_display_name", category_compute_display_name).depends(&["parent_id"]),
            Method::new("_search_display_name", category_search_display_name).model(),
        ]
    }
}

method! {
    /// `_get_default_color(self)` (res_partner.py:238): a random color index.
    async fn _get_default_color(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(randint_1_11())))
    }
}

method! {
    /// `_compute_display_name(self)` (res_partner.py:250).
    ///
    /// Return the categories' display name, including their direct
    /// parent by default.
    async fn category_compute_display_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for category in recs.iter() {
            let mut names: Vec<String> = Vec::new();
            let mut current = category.clone();
            while !current.is_empty() {
                names.push(current.get("name").await?.to_string());
                current = current.recs("parent_id").await?;
            }
            names.reverse();
            category.set("display_name", names.join(" / ")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_display_name(self, operator, value)` (res_partner.py:263):
    /// extend the name search with the whole subtree of the matching
    /// categories.
    async fn category_search_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", "ilike".to_string())?;
        let _value: Value = p.get("value", Value::Null)?;
        p.done()?;
        let domain = cx.call_super(recs, args, kwargs).await?;
        if operator.ends_with("like") {
            if operator.starts_with("not") {
                // Python returns NotImplemented; the caller surfaces it as an
                // internal error (see the status file)
                return Err(OdooError::internal("NotImplemented"));
            }
            // `('id', 'child_of', tuple(self._search(domain)))`: the ids
            // matching the name domain, as a tuple value
            let empty = v!([]);
            let matching = recs.search(&domain_ret_value(domain, "domain")?.unwrap_or(empty), 0, None, None).await?;
            let ids = Value::Tuple(matching.ids().iter().map(Id::to_value).collect());
            return Ok(Ret::Value(v!([v!(["id", "child_of", ids])])));
        }
        Ok(domain)
    }
}

/// The legacy domain list of a `Ret`, if it carries one.
fn domain_ret_value(ret: Ret, what: &str) -> OdooResult<Option<Value>> {
    match ret {
        Ret::Value(value) => Ok(Some(value)),
        _ => Err(OdooError::internal(format!("{what} did not return a domain"))),
    }
}

/// The value of a `Ret`, for the dispatched calls that return one (the
/// `models_write.rs` idiom).
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

// ---------------------------------------------------------------------------
// `ResPartner` -- the defining ModelDef (fields; methods per submodule).
// ---------------------------------------------------------------------------

/// `res.partner` (`models.Model`): the contacts (res_partner.py:272).
pub struct ResPartner;

impl ModelDef for ResPartner {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec![
                "format.address.mixin".into(),
                "format.vat.label.mixin".into(),
                "avatar.mixin".into(),
                "properties.base.definition.mixin".into(),
            ],
            ..ModelMeta::new("res.partner")
        }
        .description("Contact")
        .order("complete_name ASC, id DESC")
        .sql_constraint(SqlConstraint::new(
            "_check_name",
            "CHECK( (type='contact' AND name IS NOT NULL) or (type!='contact') )",
            "Contacts require a name",
        ))
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").index(true),
            // complete_name is searchable (`_rec_names_search`); the attribute
            // itself is not carried by ModelMeta yet (contract gap)
            FieldDef::char("complete_name").compute("_compute_complete_name").store(true).index(true),
            FieldDef::many2one("parent_id", "res.partner").string("Related Company").index(true),
            // It's Stored intentionally and will act in place of `company_name`
            FieldDef::char("parent_name").related("parent_id.name").readonly(true).store(false).string("Parent name"),
            FieldDef::one2many("child_ids", "res.partner", "parent_id")
                .string("Related Contacts")
                .domain(v!([v!(["active", "=", true])]))
                .context(vals! {"active_test": v!(false)}),
            FieldDef::char("ref").string("Reference").index(IndexSpec::BTreeNotNull),
            FieldDef::selection("lang", SelectionSpec::Method("_lang_get"))
                .string("Language")
                .compute("_compute_lang")
                .readonly(false)
                .store(true)
                .help("All the emails and documents sent to this contact will be translated in this language."),
            FieldDef::integer("active_lang_count").compute("_compute_active_lang_count"),
            FieldDef::selection("tz", SelectionSpec::Static(_TZS.clone()))
                .string("Timezone")
                .default("_default_tz")
                .help("When printing documents and exporting/importing data, time values are computed according to this timezone.\n\
                       If the timezone is not set, UTC (Coordinated Universal Time) is used.\n\
                       Anywhere else, time values are computed according to the time offset of your web client."),
            FieldDef::char("tz_offset").compute("_compute_tz_offset").string("Timezone offset"),
            // Warning: user_id is a Salesperson, not the inverse of partner_id in res.users.
            // For the latter, see user_ids and main_user_id.
            FieldDef::many2one("user_id", "res.users")
                .string("Salesperson")
                .compute("_compute_user_id")
                .precompute(true) // avoid queries post-create
                .readonly(false)
                .store(true)
                .help("The internal user in charge of this contact."),
            FieldDef::char("vat")
                .string("Tax ID")
                .index(IndexSpec::BTreeNotNull)
                .inverse("_inverse_vat")
                .help("You can use '/' to indicate that the customer has no Tax ID."),
            FieldDef::boolean("has_vat")
                .string("Has Tax ID")
                .compute("_compute_has_vat")
                .compute_sudo(true)
                .compute_sql("_compute_sql_has_vat")
                .help("Technical field indicating whether the Tax ID is not a placeholder.\
                       Returns False for placeholder values such as '/', 'NA', 'na', or an empty string."),
            FieldDef::json("additional_identifiers").string("Additional Identifiers").copy(false),
            FieldDef::json("available_additional_identifiers_metadata")
                .compute("_compute_available_additional_identifiers_metadata"),
            FieldDef::char("vat_label").string("Tax ID Label").compute("_compute_vat_label"),
            FieldDef::many2one("same_vat_partner_id", "res.partner")
                .string("Partner with same Tax ID")
                .compute("_compute_same_vat_partner_id")
                .store(false),
            FieldDef::one2many("bank_ids", "res.partner.bank", "partner_id").string("Banks"),
            FieldDef::char("website").string("Website Link"),
            FieldDef::html("comment").string("Notes"),
            FieldDef::many2many(
                "category_id",
                "res.partner.category",
                // Python leaves the relation implicit; the setup computes it as
                // '%s_%s_rel' % sorted([res_partner, res_partner_category])
                "res_partner_res_partner_category_rel",
                "partner_id",
                "category_id",
            )
            .string("Tags")
            .default("_default_category"),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::boolean("employee").help("Check this box if this contact is an Employee."),
            FieldDef::char("function").string("Job Position"),
            FieldDef::selection(
                "type",
                SelectionSpec::Static(vec![
                    ("contact".into(), "Contact".into()),
                    ("invoice".into(), "Invoice".into()),
                    ("delivery".into(), "Delivery".into()),
                    ("other".into(), "Other".into()),
                ]),
            )
            .string("Address Type")
            .default(v!("contact")),
            FieldDef::char("type_address_label").string("Address Type Description").compute("_compute_type_address_label"),
            // address fields
            FieldDef::char("street"),
            FieldDef::char("street2"),
            FieldDef::char("zip"),
            FieldDef::char("city"),
            FieldDef::many2one("state_id", "res.country.state")
                .string("State")
                .ondelete("restrict")
                .index(IndexSpec::BTreeNotNull)
                .domain("[('country_id', '=?', country_id)]"),
            FieldDef::many2one("country_id", "res.country")
                .string("Country")
                .ondelete("restrict")
                .index(IndexSpec::BTreeNotNull)
                .inverse("_inverse_vat"),
            FieldDef::char("country_code").related("country_id.code").string("Country Code"),
            FieldDef::float("partner_latitude").string("Latitude").digits((10, 7)),
            FieldDef::float("partner_longitude").string("Longitude").digits((10, 7)),
            FieldDef::char("email"),
            FieldDef::char("email_formatted")
                .string("Formatted Email")
                .compute("_compute_email_formatted")
                .help("Format email address \"Name <email@domain>\""),
            FieldDef::char("phone"),
            FieldDef::boolean("is_company")
                .string("Is a Company")
                .default(v!(false))
                .compute("_compute_is_company")
                .store(true)
                .help("Check if the contact is a company, otherwise it is a person"),
            FieldDef::boolean("is_public").compute("_compute_is_public").compute_sudo(true),
            FieldDef::many2one("industry_id", "res.partner.industry").string("Industry"),
            FieldDef::many2one("company_id", "res.company").string("Company").index(true),
            FieldDef::integer("color").string("Color Index").default(v!(0)),
            FieldDef::one2many("user_ids", "res.users", "partner_id").string("Users").bypass_search_access(true),
            FieldDef::many2one("main_user_id", "res.users")
                .string("Main User")
                .compute("_compute_main_user_id")
                .help("There can be several users related to the same partner. \
                       When a single user is needed, this field attempts to find the most appropriate one."),
            FieldDef::boolean("partner_share")
                .string("Share Partner")
                .compute("_compute_partner_share")
                .store(true)
                .help("Either customer (not a user), either shared user. Indicated the current partner is a customer without \
                       access or with a limited access created for sharing data."),
            FieldDef::char("contact_address").compute("_compute_address").string("Complete Address"),
            FieldDef::char("address").compute("_compute_address").string("Address (without name)"),
            FieldDef::char("contact_address_inline").compute("_compute_address").string("Complete Address inline"),
            FieldDef::char("address_inline").compute("_compute_address").string("Address inline (without name)"),
            // technical field used for managing commercial fields
            FieldDef::many2one("commercial_partner_id", "res.partner")
                .string("Commercial Entity")
                .compute("_compute_commercial_partner")
                .store(true)
                .recursive(true)
                .index(true),
            FieldDef::char("commercial_company_name")
                .string("Company Name Entity")
                .related("commercial_partner_id.name")
                .store(true),
            FieldDef::char("barcode")
                .help("Use a barcode to identify this contact.")
                .copy(false)
                .company_dependent(),
            // hack to allow using plain browse record in qweb views, and used in ir.qweb.field.contact
            FieldDef::many2one("self", "res.partner").compute("_compute_get_ids"),
            FieldDef::json("application_statistics").string("Stats").compute("_compute_application_statistics"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let methods = vec![
            // the selection callables of the lang / tz fields (res_partner.py:131-139)
            Method::new("_lang_get", _lang_get).model(),
            // defaults and default_get (crud.rs)
            Method::new("_default_category", default_category),
            Method::new("_default_tz", default_tz),
            Method::new("default_get", default_get).model(),
            // computes, checks and onchanges (compute.rs)
            Method::new("_compute_application_statistics", _compute_application_statistics),
            Method::new("_compute_application_statistics_hook", _compute_application_statistics_hook).private(),
            Method::new("_get_street_split", _get_street_split),
            Method::new("_compute_avatar_1920", _compute_avatar_1920)
                .depends(&["name", "user_ids.share", "image_1920", "is_company", "type"]),
            Method::new("_compute_avatar_1024", _compute_avatar_1024)
                .depends(&["name", "user_ids.share", "image_1024", "is_company", "type"]),
            Method::new("_compute_avatar_512", _compute_avatar_512)
                .depends(&["name", "user_ids.share", "image_512", "is_company", "type"]),
            Method::new("_compute_avatar_256", _compute_avatar_256)
                .depends(&["name", "user_ids.share", "image_256", "is_company", "type"]),
            Method::new("_compute_avatar_128", _compute_avatar_128)
                .depends(&["name", "user_ids.share", "image_128", "is_company", "type"]),
            Method::new("_compute_avatar", _compute_avatar),
            Method::new("_avatar_get_placeholder_path", _avatar_get_placeholder_path),
            Method::new("_get_complete_name", _get_complete_name),
            Method::new("_compute_complete_name", _compute_complete_name)
                .depends(&["is_company", "name", "parent_id.name", "type", "commercial_company_name"]),
            Method::new("_compute_lang", _compute_lang).depends(&["parent_id"]),
            Method::new("_compute_active_lang_count", _compute_active_lang_count).depends(&["lang"]),
            Method::new("_compute_tz_offset", _compute_tz_offset).depends(&["tz"]),
            Method::new("_compute_user_id", _compute_user_id).depends(&["parent_id"]),
            Method::new("_compute_main_user_id", _compute_main_user_id)
                .depends_context(&["uid"])
                .depends(&["user_ids.active", "user_ids.share"]),
            Method::new("_compute_partner_share", _compute_partner_share).depends(&["user_ids.share", "user_ids.active"]),
            Method::new("_compute_same_vat_partner_id", _compute_same_vat_partner_id)
                .depends(&["vat", "company_id", "country_id"]),
            Method::new("_compute_vat_label", _compute_vat_label).depends_context(&["company"]),
            Method::new("_compute_type_address_label", _compute_type_address_label).depends(&["parent_id", "type"]),
            Method::new("_compute_address", _compute_address).depends_context(&["lang"]),
            Method::new("_compute_get_ids", _compute_get_ids),
            Method::new("_compute_commercial_partner", _compute_commercial_partner)
                .depends(&["parent_id.commercial_partner_id", "parent_id"]),
            Method::new("_check_parent_id", _check_parent_id).constrains(&["parent_id"]),
            Method::new("_check_partner_company", _check_partner_company).constrains(&["company_id"]),
            Method::new("onchange_parent_id", onchange_parent_id).onchange(&["parent_id"]),
            Method::new("_onchange_country_id", _onchange_country_id).onchange(&["country_id"]),
            Method::new("_onchange_state", _onchange_state).onchange(&["state_id"]),
            Method::new("_onchange_company_id", _onchange_company_id).onchange(&["parent_id", "company_id"]),
            Method::new("_compute_email_formatted", _compute_email_formatted).depends(&["name", "email"]),
            Method::new("_check_barcode_unicity", _check_barcode_unicity).constrains(&["barcode"]),
            Method::new("_check_users_email", _check_users_email).constrains(&["email"]),
            Method::new("_compute_has_vat", _compute_has_vat).depends(&["vat"]),
            Method::new("_compute_sql_has_vat", _compute_sql_has_vat),
            Method::new("_compute_is_company", _compute_is_company).depends(&["has_vat", "commercial_partner_id"]),
            Method::new("_compute_is_public", _compute_is_public),
            Method::new("_compute_display_name", _compute_display_name)
                .depends(&["complete_name", "email", "vat", "additional_identifiers", "state_id", "country_id"])
                .depends_context(&[
                    "show_address",
                    "partner_show_db_id",
                    "show_email",
                    "show_identifier",
                    "lang",
                    "formatted_display_name",
                ]),
            Method::new("name_create", partner_name_create).model().returns(None),
            // (the two `returns` of the Python decorators: name_create has none,
            // find_or_create is `@api.returns('model', None, None)` -- the port
            // advertises the model only)
            // the address / display family (address.rs)
            Method::new("_address_fields", _address_fields).model(),
            Method::new("_formatting_address_fields", _formatting_address_fields).model(),
            Method::new("_get_address_values", _get_address_values),
            Method::new("_update_address", _update_address),
            Method::new("_get_default_address_format", _get_default_address_format).model(),
            Method::new("_get_address_format", _get_address_format),
            Method::new("_prepare_display_address", _prepare_display_address),
            Method::new("_display_address", _display_address),
            Method::new("_display_address_depends", _display_address_depends),
            Method::new("get_import_templates", get_import_templates).model(),
            Method::new("_check_import_consistency", _check_import_consistency).model(),
            // the commercial-fields synchronization family (sync.rs)
            Method::new("_convert_fields_to_values", _convert_fields_to_values),
            Method::new("_commercial_fields", _commercial_fields).model(),
            Method::new("_synced_commercial_fields", _synced_commercial_fields).model(),
            Method::new("_get_commercial_values", _get_commercial_values),
            Method::new("_get_synced_commercial_values", _get_synced_commercial_values),
            Method::new("_apply_synced_identifiers", _apply_synced_identifiers),
            Method::new("_write_commercial_sync", _write_commercial_sync),
            Method::new("_company_dependent_commercial_fields", _company_dependent_commercial_fields).model(),
            Method::new("_commercial_sync_from_company", _commercial_sync_from_company),
            Method::new("_company_dependent_commercial_sync", _company_dependent_commercial_sync),
            Method::new("_commercial_sync_to_descendants", _commercial_sync_to_descendants),
            Method::new("_fields_sync", _fields_sync),
            Method::new("_children_sync", _children_sync),
            Method::new("_handle_first_contact_creation", _handle_first_contact_creation),
            // create / write / unlink (crud.rs)
            Method::new("write", partner_write),
            Method::new("create", partner_create).create_multi(),
            Method::new("_unlink_except_user", _unlink_except_user).ondelete(false),
            Method::new("_load_records_create", _load_records_create),
            Method::new("_create_parent_from_name", _create_parent_from_name),
            Method::new("_create_contact_parent_company", _create_contact_parent_company),
            Method::new("open_commercial_entity", open_commercial_entity),
            Method::new("find_or_create", find_or_create).model().returns(Some("model")),
            Method::new("address_get", address_get),
            Method::new("view_header_get", view_header_get).model(),
            Method::new("_clean_website", _clean_website),
        ];
        // Note: `@api.depends(lambda self: self._display_address_depends())`
        // of `_compute_address` is a dynamic depends and has no equivalent in
        // `Method::depends` (see the status file); `_compute_address` keeps
        // only its `@api.depends_context('lang')`.
        methods
    }
}

/// The classes of this unit file, for `models::all()`, in the order the Python
/// file registers them.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![Arc::new(FormatVatLabelMixin), Arc::new(FormatAddressMixin), Arc::new(ResPartnerCategory), Arc::new(ResPartner)]
}

#[cfg(test)]
#[path = "res_partner/tests.rs"]
mod tests;
