//! Port of `odoo/addons/base/models/res_company.py` (unit base-res-company).

use std::io::Read as _;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::cache::OrmCache;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, SelectionSpec};
use odoo_orm::method;
use odoo_orm::model_class::SqlConstraint;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

// ---------------------------------------------------------------------------
// Module-level constants and helpers (res_company.py:19-57).
// ---------------------------------------------------------------------------

/// `_cached_data_fields` (res_company.py:68-70): the fields the stable cache
/// of the `CachedModel` keeps for every company.
pub const CACHED_DATA_FIELDS: &[&str] =
    &["name", "active", "sequence", "currency_id", "parent_id", "parent_path", "partner_id"];

/// `_clear_asset_cache_on_fields` (res_company.py:67): the fields whose change
/// must invalidate the `assets` ormcache (they end up in the report styles,
/// see `asset_styles_company_report`).
pub const CLEAR_ASSET_CACHE_ON_FIELDS: &[&str] =
    &["font", "primary_color", "secondary_color", "external_report_layout_id"];

/// The attributes `company_default_for(fname, target_model, target_fname)`
/// (res_company.py:19) computes for a company-dependent field: how the field
/// of `res.company` syncs with `ir.default`.
///
/// The Python helper returns field-definition kwargs (`compute`, `inverse`,
/// `compute_sql`, `compute_sudo`, `write_sequence`); the port's `FieldDef`
/// cannot carry custom parameters (`company_default_for` is not a known field
/// parameter, and `compute_sql` / `write_sequence` do not exist in the port
/// yet), so the helper keeps the data only and the three function bodies below
/// stay `todo!()` (see the status file).
#[derive(Clone, Debug)]
pub struct CompanyDefaultFor {
    /// The name of the company field on `res.company` (`fname`).
    pub fname: &'static str,
    /// The model holding the company-dependent field (`target_model`).
    pub target_model: &'static str,
    /// The company-dependent field of ``target_model`` (`target_fname`).
    pub target_fname: &'static str,
}

/// `_compute_from_ir_default(self)` (res_company.py:21): the compute of a
/// `company_default_for` field -- the `ir.default` fallback of the target
/// field, for every company of ``recs``.
///
/// The Python closure captures `fname` / `target_model` / `target_fname`; the
/// port passes them explicitly. It needs
/// `Field.get_company_dependent_fallback`, which the port does not have yet.
pub async fn _compute_from_ir_default(
    _recs: &Records,
    _fname: &str,
    _target_model: &str,
    _target_fname: &str,
) -> OdooResult<()> {
    todo!("TODO(port): res_company.py:21 needs Field.get_company_dependent_fallback (unit orm-fields-2)")
}

/// `_inverse_to_ir_default(self)` (res_company.py:30): the inverse of a
/// `company_default_for` field -- write the value back to `ir.default` as
/// superuser (guarding against invalidation).
pub async fn _inverse_to_ir_default(
    _recs: &Records,
    _fname: &str,
    _target_model: &str,
    _target_fname: &str,
) -> OdooResult<()> {
    todo!("TODO(port): res_company.py:30 needs Field.convert_to_cache and ir.default.set (unit orm-fields-2 / base-ir-model-data)")
}

/// `_compute_sql_ir_default(self, table)` (res_company.py:36): the SQL
/// expression of a `company_default_for` field -- a `jsonb` lookup of the
/// per-company defaults, joined on the comodel for a many2one.
pub async fn _compute_sql_ir_default(
    _recs: &Records,
    _fname: &str,
    _target_model: &str,
    _target_fname: &str,
    _table: &odoo_orm::query::TableSQL,
) -> OdooResult<odoo_tools::sql::SQL> {
    todo!("TODO(port): res_company.py:36 needs Field.get_company_dependent_fallback and the query-join API (unit orm-fields-2 / orm-domain)")
}

// ---------------------------------------------------------------------------
// `ResCompany` (res_company.py:60).
// ---------------------------------------------------------------------------

/// `res.company` (`models.CachedModel`): a legal entity within the Odoo
/// database; Odoo supports multi-company environments where each company has
/// its own settings, chart of accounts, and business data.
pub struct ResCompany;

impl ModelDef for ResCompany {
    fn module(&self) -> &'static str {
        "base"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta {
            inherit: vec!["format.address.mixin".into(), "format.vat.label.mixin".into()],
            ..ModelMeta::new("res.company")
        }
        .description("Company")
        .order("sequence, name")
        .parent_store()
        .sql_constraint(SqlConstraint::new("_name_uniq", "unique (name)", "The company name must be unique!"))
        // Python also carries `_explanation` ("Represents a legal entity..."),
        // which `ModelMeta` has no slot for (see the status file).
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::char("name").related("partner_id.name").string("Company Name").required(true).store(true).readonly(false),
            FieldDef::boolean("active").default(v!(true)),
            FieldDef::integer("sequence").help("Used to order Companies in the company switcher").default(v!(10)),
            FieldDef::many2one("parent_id", "res.company").string("Parent Company").index(true).ondelete("restrict"),
            FieldDef::one2many("child_ids", "res.company", "parent_id").string("Branches"),
            FieldDef::one2many("all_child_ids", "res.company", "parent_id").context(vals! {"active_test": false}),
            FieldDef::char("parent_path").index(true),
            // Python leaves the relation of these two non-stored many2manys
            // implicit: `Many2many._setup_relation` stores no relation table on
            // a non-stored field -- empty strings count as unset and the setup
            // nulls them (fields_relational.rs).
            FieldDef::many2many("parent_ids", "res.company", "", "", "").compute("_compute_parent_ids").compute_sudo(true),
            FieldDef::many2one("root_id", "res.company").compute("_compute_parent_ids").compute_sudo(true),
            FieldDef::many2one("partner_id", "res.partner").string("Partner").required(true).index(true),
            FieldDef::html("report_header").string("Company Tagline").translate(true)
                .help("Company tagline, which is included in a printed document's header or footer (depending on the selected layout)."),
            FieldDef::html("report_footer").string("Report Footer").translate(true)
                .help("Footer text displayed at the bottom of all reports."),
            FieldDef::html("company_details").string("Company Details").translate(true)
                .help("Header text displayed at the top of all reports.")
                .compute("_compute_parent_fields")
                .store(true)
                .readonly(false)
                .recursive(true),
            FieldDef::boolean("is_company_details_empty").compute("_compute_empty_company_details"),
            FieldDef::binary("logo").related("partner_id.image_1920").default("_get_logo").string("Company Logo").readonly(false),
            FieldDef::binary("logo_web").compute("_compute_logo_web").store(true),
            FieldDef::boolean("uses_default_logo").compute("_compute_uses_default_logo").store(true),
            FieldDef::many2one("currency_id", "res.currency").string("Currency").required(true).default("_default_currency_id"),
            FieldDef::many2many("user_ids", "res.users", "res_company_users_rel", "cid", "user_id").string("Accepted Users"),
            FieldDef::char("street").compute("_compute_address").inverse("_inverse_street"),
            FieldDef::char("street2").compute("_compute_address").inverse("_inverse_street2"),
            FieldDef::char("zip").compute("_compute_address").inverse("_inverse_zip"),
            FieldDef::char("city").compute("_compute_address").inverse("_inverse_city"),
            FieldDef::many2one("state_id", "res.country.state")
                .compute("_compute_address")
                .inverse("_inverse_state")
                .string("Fed. State")
                .domain("[('country_id', '=?', country_id)]"),
            FieldDef::one2many("bank_ids", "res.partner.bank", "partner_id").related("partner_id.bank_ids").readonly(false),
            FieldDef::many2one("country_id", "res.country").compute("_compute_address").inverse("_inverse_country").string("Country"),
            // Technical field to hide country specific fields in company form view
            FieldDef::char("country_code").related("country_id.code").depends(&["country_id"]),
            FieldDef::char("email").related("partner_id.email").store(true).readonly(false),
            FieldDef::char("phone").related("partner_id.phone").store(true).readonly(false),
            FieldDef::char("website").related("partner_id.website").readonly(false),
            FieldDef::char("vat").related("partner_id.vat").string("Tax ID").readonly(false),
            FieldDef::boolean("has_vat").related("partner_id.has_vat").depends(&["vat"]),
            FieldDef::json("additional_identifiers").related("partner_id.additional_identifiers").readonly(false),
            FieldDef::json("available_additional_identifiers_metadata").related("partner_id.available_additional_identifiers_metadata"),
            FieldDef::many2one("paperformat_id", "report.paperformat").string("Paper format").default("_default_paperformat_id"),
            FieldDef::many2one("external_report_layout_id", "ir.ui.view").string("Document Template"),
            FieldDef::selection(
                "report_tables_id",
                SelectionSpec::Static(vec![
                    ("light".into(), "Light".into()),
                    ("boxed".into(), "Boxed".into()),
                    ("bold".into(), "Bold".into()),
                    ("striped".into(), "Striped".into()),
                    ("bubble".into(), "Bubble".into()),
                    ("column".into(), "Column".into()),
                    ("compact".into(), "Compact".into()),
                ]),
            )
            .string("Table Design")
            .default(v!("light")),
            FieldDef::selection(
                "font",
                SelectionSpec::Static(vec![
                    ("Lato".into(), "Lato".into()),
                    ("Roboto".into(), "Roboto".into()),
                    ("Open_Sans".into(), "Open Sans".into()),
                    ("Montserrat".into(), "Montserrat".into()),
                    ("Oswald".into(), "Oswald".into()),
                    ("Raleway".into(), "Raleway".into()),
                    ("Tajawal".into(), "Tajawal".into()),
                    ("Noto_Sans_Mono".into(), "Noto Sans Mono".into()),
                ]),
            )
            .default(v!("Lato")),
            FieldDef::char("primary_color"),
            FieldDef::char("secondary_color"),
            FieldDef::integer("color").compute("_compute_color").inverse("_inverse_color"),
            FieldDef::many2many("uninstalled_l10n_module_ids", "ir.module.module", "", "", "")
                .compute("_compute_uninstalled_l10n_module_ids"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        let mut methods = vec![
            Method::new("copy", company_copy),
            Method::new("_get_logo", company_get_logo),
            Method::new("_default_currency_id", company_default_currency_id),
            Method::new("_default_paperformat_id", company_default_paperformat_id),
            Method::new("init", company_init),
            Method::new("_get_company_root_delegated_field_names", company_get_root_delegated_field_names),
            Method::new("_get_company_address_field_names", company_get_company_address_field_names),
            Method::new("_get_company_address_update", company_get_company_address_update),
            Method::new("_compute_parent_fields", company_compute_parent_fields)
                .depends(&["parent_id", "parent_id.company_details"]),
            Method::new("_compute_parent_ids", company_compute_parent_ids).depends(&["parent_path"]),
            // Python: `@api.depends(lambda self: [f'partner_id.{fname}' for
            // fname in self._get_company_address_field_names()])` -- the
            // computed result, written out (the address field names are
            // constant)
            Method::new("_compute_address", company_compute_address).depends(&[
                "partner_id.street",
                "partner_id.street2",
                "partner_id.city",
                "partner_id.zip",
                "partner_id.state_id",
                "partner_id.country_id",
            ]),
            Method::new("_inverse_street", company_inverse_street),
            Method::new("_inverse_street2", company_inverse_street2),
            Method::new("_inverse_zip", company_inverse_zip),
            Method::new("_inverse_city", company_inverse_city),
            Method::new("_inverse_state", company_inverse_state),
            Method::new("_inverse_country", company_inverse_country),
            Method::new("_compute_logo_web", company_compute_logo_web).depends(&["partner_id.image_1920"]),
            Method::new("_compute_uses_default_logo", company_compute_uses_default_logo).depends(&["partner_id.image_1920"]),
            Method::new("_compute_color", company_compute_color).depends(&["root_id"]),
            Method::new("_inverse_color", company_inverse_color),
            Method::new("_onchange_state", company_onchange_state).onchange(&["state_id"]),
            Method::new("_onchange_country_id", company_onchange_country_id).onchange(&["country_id"]),
            Method::new("_onchange_parent_id", company_onchange_parent_id).onchange(&["parent_id"]),
            Method::new("_compute_uninstalled_l10n_module_ids", company_compute_uninstalled_l10n_module_ids)
                .depends(&["country_id"]),
            Method::new("install_l10n_modules", company_install_l10n_modules),
            Method::new("_get_view", company_get_view).model(),
            Method::new("_search_display_name", company_search_display_name).model(),
            Method::new("_compute_empty_company_details", company_compute_empty_company_details)
                .depends(&["company_details"]),
            Method::new("create", company_create).create_multi(),
            Method::new("write", company_write),
            Method::new("_check_active", company_check_active).constrains(&["active"]),
            // Python: `@api.constrains(lambda self:
            // self._get_company_root_delegated_field_names() + ['parent_id'])`
            // -- the computed result, written out
            Method::new("_check_root_delegated_fields", company_check_root_delegated_fields)
                .constrains(&["currency_id", "parent_id"]),
            Method::new("_get_main_company", company_get_main_company).model(),
            Method::new("__accessible_branches", company_accessible_branches)
                .ormcache("default", &["frozenset(self.env.companies.ids)", "self.id", "self.env.uid"]),
            Method::new("_accessible_branches", company_accessible_branches_recordset),
            Method::new("_all_branches_selected", company_all_branches_selected),
            Method::new("action_all_company_branches", company_action_all_company_branches),
            Method::new("_get_public_user", company_get_public_user),
            Method::new("_init_company_defaults", company_init_company_defaults),
            Method::new("_get_zeep_cache__", company_get_zeep_cache).ormcache("stable", &["self.id"]),
            Method::new("_get_zeep_client__", company_get_zeep_client),
        ];
        // `ResCompany(models.CachedModel)`: the methods inherited from
        // `CachedModel` (`_cached_data`, `_fetch_field`, `exists`, `get_all`).
        methods.extend(odoo_orm::models_cached::cached_model_methods());
        methods
        // Python `_valid_field_parameter` (res_company.py:550) additionally
        // accepts the `company_default_for` field parameter; the port has no
        // per-model hook for it (`FieldDef::valid_field_parameter` is not part
        // of a method chain) -- dropped, see the status file.
    }
}

// ---------------------------------------------------------------------------
// The dispatched-call helpers.
// ---------------------------------------------------------------------------

/// The value of a dispatched call (an `internal` error for the other shapes),
/// like the `models_write.rs` idiom of the ORM.
pub(crate) fn ret_value(ret: Ret, what: &str) -> OdooResult<Value> {
    match ret {
        Ret::Value(value) => Ok(value),
        _ => Err(OdooError::internal(format!("{what} did not return a value"))),
    }
}

/// A dispatched call that returned a list of strings.
async fn string_list(recs: &Records, method: &str) -> OdooResult<Vec<String>> {
    let value = ret_value(recs.call(method, &[], &Object::new()).await?, method)?;
    Ok(value.as_slice().unwrap_or_default().iter().filter_map(|item| item.as_str().map(str::to_string)).collect())
}

/// The `_get_company_root_delegated_field_names()` of ``recs``, dispatched.
async fn root_delegated_field_names(recs: &Records) -> OdooResult<Vec<String>> {
    string_list(recs, "_get_company_root_delegated_field_names").await
}

/// The `_get_company_address_field_names()` of ``recs``, dispatched.
async fn company_address_field_names(recs: &Records) -> OdooResult<Vec<String>> {
    string_list(recs, "_get_company_address_field_names").await
}

// ---------------------------------------------------------------------------
// The methods, in the order of the Python file.
// ---------------------------------------------------------------------------

/// `modules.module.current_test` (res_company.py:309): whether the server is
/// running the tests; a global of `odoo.modules`, not ported yet.
fn current_test() -> bool {
    todo!("TODO(port): res_company.py:309 uses modules.module.current_test (unit modules-loading)")
}

method! {
    /// `copy(self, default=None)` (res_company.py:72): duplicating a company
    /// is not allowed.
    pub async fn company_copy(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _default: Option<Object> = p.opt("default")?;
        p.done()?;
        Err(OdooError::user("Duplicating a company is not allowed. Please create a new company instead."))
    }
}

method! {
    /// `_get_logo(self)` (res_company.py:75): the default logo, from the data
    /// files of the base addon.
    pub async fn company_get_logo(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut file = odoo_tools::misc::file_open("base/static/img/res_company_logo.png", "rb", &[], &[])?;
        let mut content = Vec::new();
        file.read_to_end(&mut content)?;
        // Python: `BinaryBytes(f.read(), filename='logo.png')` -- the filename
        // of the binary has no equivalent in the port's values
        Ok(Ret::Value(Value::binary(content)))
    }
}

method! {
    /// `_default_currency_id(self)` (res_company.py:79): the currency of the
    /// user's company.
    pub async fn company_default_currency_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        if !recs.env().registry().ready {
            // The database is being initialized, `_init_column` calls and
            // tries to access the cache.
            let table = recs.class().table();
            let columns = odoo_tools::sql::table_columns(recs.env().cr(), &table).await?;
            if !CACHED_DATA_FIELDS.iter().all(|fname| columns.contains_key(*fname)) {
                return Ok(Ret::Value(null));
            }
        }
        let currency = recs.env().user().recs("company_id").await?.get("currency_id").await?;
        Ok(Ret::Value(currency))
    }
}

method! {
    /// The `default=lambda self: self.env.ref('base.paperformat_euro',
    /// raise_if_not_found=False)` of `paperformat_id` (res_company.py:132).
    pub async fn company_default_paperformat_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let paperformat = recs.env().ref_("base.paperformat_euro", false).await?;
        let ids = paperformat.map(|paperformat| paperformat.ids().iter().map(Id::to_value).collect::<Vec<_>>());
        Ok(Ret::Value(Value::from_vec(ids.unwrap_or_default())))
    }
}

method! {
    /// `init(self)` (res_company.py:154): give the companies without a
    /// paperformat the euro one.
    pub async fn company_init(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let companies = recs.search(&v!([v!(["paperformat_id", "=", false])]), 0, None, None).await?;
        let paperformat_euro = recs.env().ref_("base.paperformat_euro", false).await?;
        if let Some(paperformat_euro) = paperformat_euro {
            for company in companies.iter() {
                company.write(vals! {"paperformat_id": paperformat_euro.id()?.to_value()}).await?;
            }
        }
        // Python: `if any(hasattr(f, 'company_default_for') for f in
        // self._fields.values())` queues a post-init hook filling the company
        // defaults; the port's `FieldDef` cannot carry the parameter
        // (res_company.py:19), so no field can declare it and the branch is
        // dead (see the status file).
        cx.call_super(recs, args, kwargs).await
    }
}

method! {
    /// `_get_company_root_delegated_field_names(self)` (res_company.py:165):
    /// the set of fields delegated to the root company.
    ///
    /// Some fields need to be identical on all branches of the company. All
    /// fields listed by this function will be copied from the root company and
    /// appear as readonly in the form view.
    /// :rtype: set
    pub async fn company_get_root_delegated_field_names(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(["currency_id"])))
    }
}

method! {
    /// `_get_company_address_field_names(self)` (res_company.py:175): a list
    /// of fields coming from the address partner to match on company address
    /// fields. Fields are labeled same on both models.
    pub async fn company_get_company_address_field_names(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!(["street", "street2", "city", "zip", "state_id", "country_id"])))
    }
}

method! {
    /// `_get_company_address_update(self, partner)` (res_company.py:180): the
    /// address values to copy from the partner.
    ///
    /// The partner recordset travels as ids, the RPC convention of the dynamic
    /// calls (see the status file).
    pub async fn company_get_company_address_update(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_ids: Vec<i64> = p.get("partner", Vec::new())?;
        p.done()?;
        let partner = recs.model("res.partner").browse(partner_ids);
        let mut update = Object::new();
        for fname in company_address_field_names(recs).await? {
            let value = partner.get(&fname).await?;
            update.insert(fname, value);
        }
        Ok(Ret::Value(Value::Object(update)))
    }
}

method! {
    /// `_compute_parent_fields(self)` (res_company.py:185,
    /// `@api.depends('parent_id', 'parent_id.company_details')`).
    pub async fn company_compute_parent_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let parent = company.recs("parent_id").await?;
            if !parent.is_empty() && !company.get("company_details").await?.is_truthy() {
                company.set("company_details", parent.get("company_details").await?).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_parent_ids(self)` (res_company.py:191, `@api.depends('parent_path')`).
    pub async fn company_compute_parent_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let newself = recs.with_context(vals! {"active_test": false});
        for company in newself.iter() {
            let parent_path = company.get("parent_path").await?;
            if parent_path.is_truthy() {
                let path = parent_path.as_str().unwrap_or_default();
                // `self.browse(int(id) for id in company.parent_path.split('/') if id)`
                let ids: Vec<i64> = path
                    .split('/')
                    .filter(|part| !part.is_empty())
                    .filter_map(|part| part.parse::<i64>().ok())
                    .collect();
                company.set("parent_ids", Value::from_vec(ids.clone())).await?;
                // `company.root_id = company.parent_ids[0]`
                let root = ids.first().copied().ok_or_else(|| {
                    OdooError::internal("list index out of range (empty parent_path)")
                })?;
                company.set("root_id", Value::from(root)).await?;
            } else {
                // `company.parent_ids = company` -- the company itself
                let own_ids = company.ids().iter().map(Id::to_value).collect::<Vec<_>>();
                company.set("parent_ids", Value::from_vec(own_ids.clone())).await?;
                company.set("root_id", own_ids.first().cloned().unwrap_or(null)).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_address(self)` (res_company.py:197): copy the address fields
    /// of the contact address of the partner.
    pub async fn company_compute_address(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `for company in self.filtered(lambda company: company.partner_id):`
        let candidates = recs
            .filtered(|company| Box::pin(async move { Ok(!company.recs("partner_id").await?.is_empty()) }))
            .await?;
        for company in candidates.iter() {
            let partner = company.recs("partner_id").await?;
            let address_data = ret_value(
                partner
                    .sudo(true)
                    .call("address_get", &[], &vals! {"adr_pref": v!(["contact"])})
                    .await?,
                "address_get",
            )?;
            // Python: `if address_data['contact']:`
            let contact_id = address_data.get("contact").and_then(Value::to_id).filter(|id| *id != 0);
            if let Some(contact_id) = contact_id {
                let contact_partner = partner.browse(contact_id).sudo(true);
                let ids = Value::from_vec(contact_partner.ids().iter().map(Id::to_value).collect::<Vec<_>>());
                let update = ret_value(
                    company.call("_get_company_address_update", &[ids], &Object::new()).await?,
                    "_get_company_address_update",
                )?;
                let Ok(update) = Object::from_value(&update) else {
                    return Err(OdooError::internal("_get_company_address_update did not return a dict"));
                };
                company.update(update).await?;
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_street(self)` (res_company.py:204).
    pub async fn company_inverse_street(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let partner = company.recs("partner_id").await?;
            partner.set("street", company.get("street").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_street2(self)` (res_company.py:208).
    pub async fn company_inverse_street2(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let partner = company.recs("partner_id").await?;
            partner.set("street2", company.get("street2").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_zip(self)` (res_company.py:212).
    pub async fn company_inverse_zip(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let partner = company.recs("partner_id").await?;
            partner.set("zip", company.get("zip").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_city(self)` (res_company.py:216).
    pub async fn company_inverse_city(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let partner = company.recs("partner_id").await?;
            partner.set("city", company.get("city").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_state(self)` (res_company.py:220).
    pub async fn company_inverse_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let partner = company.recs("partner_id").await?;
            partner.set("state_id", company.get("state_id").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_country(self)` (res_company.py:224).
    pub async fn company_inverse_country(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let partner = company.recs("partner_id").await?;
            partner.set("country_id", company.get("country_id").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_logo_web(self)` (res_company.py:229,
    /// `@api.depends('partner_id.image_1920')`).
    pub async fn company_compute_logo_web(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let img = company.recs("partner_id").await?.get("image_1920").await?;
            // Python: `company.logo_web = img and BinaryBytes(image_process(img.content, size=(180, 0)))`
            let value = if !img.is_truthy() {
                Value::Bool(false)
            } else {
                match odoo_tools::image::image_process(img.as_binary().unwrap_or_default(), (180, 0), false, 0, false, "", None, "", 0)? {
                    Some(content) => Value::binary(content),
                    None => Value::Bool(false),
                }
            };
            company.set("logo_web", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_uses_default_logo(self)` (res_company.py:235,
    /// `@api.depends('partner_id.image_1920')`).
    pub async fn company_compute_uses_default_logo(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let default_logo = ret_value(recs.call("_get_logo", &[], &Object::new()).await?, "_get_logo")?;
        for company in recs.iter() {
            let logo = company.get("logo").await?;
            let same_content = match (logo.as_binary(), default_logo.as_binary()) {
                (Some(logo), Some(default)) => logo == default,
                _ => false,
            };
            company.set("uses_default_logo", Value::from(!logo.is_truthy() || same_content)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_color(self)` (res_company.py:241, `@api.depends('root_id')`).
    pub async fn company_compute_color(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let root = company.recs("root_id").await?;
            let color = root.recs("partner_id").await?.get("color").await?;
            let value = if color.is_truthy() {
                color
            } else {
                // Python: `company.root_id._origin.id % 12`
                let id = root.origin().id()?;
                let id = id
                    .as_i64()
                    .ok_or_else(|| OdooError::internal("unsupported operand type(s) for %: 'NewId' and 'int'"))?;
                Value::from(id % 12)
            };
            company.set("color", value).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_inverse_color(self)` (res_company.py:245).
    pub async fn company_inverse_color(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let root = company.recs("root_id").await?;
            root.recs("partner_id").await?.set("color", company.get("color").await?).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_state(self)` (res_company.py:250, `@api.onchange('state_id')`).
    pub async fn company_onchange_state(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let country = recs.recs("state_id").await?.get("country_id").await?;
        if country.is_truthy() {
            recs.set("country_id", country).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_country_id(self)` (res_company.py:255, `@api.onchange('country_id')`).
    pub async fn company_onchange_country_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let currency = recs.recs("country_id").await?.get("currency_id").await?;
        if currency.is_truthy() {
            recs.set("currency_id", currency).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_onchange_parent_id(self)` (res_company.py:260, `@api.onchange('parent_id')`).
    pub async fn company_onchange_parent_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let parent = recs.recs("parent_id").await?;
        if !parent.is_empty() {
            for fname in root_delegated_field_names(recs).await? {
                let own = recs.get(&fname).await?;
                let parent_value = parent.get(&fname).await?;
                if !own.py_eq(&parent_value) {
                    recs.set(&fname, parent_value).await?;
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_compute_uninstalled_l10n_module_ids(self)` (res_company.py:267,
    /// `@api.depends('country_id')`).
    ///
    /// This will only compute uninstalled modules with auto-install without
    /// recursion, the rest will eventually be handled by `button_install`.
    pub async fn company_compute_uninstalled_l10n_module_ids(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.model("ir.module.module").flush_model(Some(&["auto_install", "country_ids", "dependencies_id"])).await?;
        recs.model("ir.module.module.dependency").flush_model(None).await?;
        let country_ids = recs.mapped_recs("country_id").await?.int_ids()?;
        let mut params = Object::new();
        params.insert("country_ids".to_string(), Value::from_vec(country_ids));
        params.insert("install_states".to_string(), v!(["installed", "to install", "to upgrade"]));
        recs.env()
            .cr()
            .execute_named(
                r#"
            SELECT country.id,
                   ARRAY_AGG(module.id)
              FROM ir_module_module module,
                   res_country country
             WHERE module.auto_install
               AND state NOT IN %(install_states)s
               AND NOT EXISTS (
                       SELECT 1
                         FROM ir_module_module_dependency d
                         JOIN ir_module_module mdep ON (d.name = mdep.name)
                        WHERE d.module_id = module.id
                          AND d.auto_install_required
                          AND mdep.state NOT IN %(install_states)s
                   )
               AND EXISTS (
                       SELECT 1
                         FROM module_country mc
                        WHERE mc.module_id = module.id
                          AND mc.country_id = country.id
                   )
               AND country.id = ANY(%(country_ids)s)
          GROUP BY country.id
        "#,
                &params,
            )
            .await?;
        // Python: `mapping = dict(self.env.cr.fetchall())`
        let mut mapping: std::collections::HashMap<i64, Vec<i64>> = std::collections::HashMap::new();
        for row in recs.env().cr().fetchall().await? {
            let Some(country_id) = row.first().and_then(Value::to_i64) else { continue };
            let module_ids = row
                .get(1)
                .and_then(Value::as_slice)
                .map(|items| items.iter().filter_map(Value::to_i64).collect::<Vec<_>>())
                .unwrap_or_default();
            mapping.insert(country_id, module_ids);
        }
        for company in recs.iter() {
            let country = company.recs("country_id").await?;
            let module_ids = country.id()?.as_i64().and_then(|id| mapping.get(&id)).cloned().unwrap_or_default();
            // Python: `self.env['ir.module.module'].browse(mapping.get(company.country_id.id))`
            company.set("uninstalled_l10n_module_ids", Value::from_vec(module_ids)).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `install_l10n_modules(self)` (res_company.py:303): install the l10n
    /// modules of the companies' countries when the server allows it.
    pub async fn company_install_l10n_modules(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.env().flush_all().await?;
        let uninstalled_modules = recs.mapped_recs("uninstalled_l10n_module_ids").await?;
        let is_ready_and_not_test = !odoo::config::config().test_enable
            && recs.env().registry().ready
            && !current_test()
            && !recs.env().context().get("install_mode").is_some_and(|value| value.is_truthy())
            && !recs.env().context().get("import_file").is_some_and(|value| value.is_truthy()); // due to savepoint when importing the file
        if !uninstalled_modules.is_empty() && is_ready_and_not_test {
            return uninstalled_modules.call("button_immediate_install", &[], &Object::new()).await;
        }
        Ok(Ret::Value(Value::from(is_ready_and_not_test)))
    }
}

method! {
    /// `_get_view(self, view_id=None, view_type='form', **options)`
    /// (res_company.py:317, `@api.model`): make the root-delegated fields
    /// readonly in the form architecture.
    pub async fn company_get_view(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let _ = recs;
        let mut p = Params::new(args, kwargs);
        let _view_id: Option<Value> = p.opt("view_id")?;
        let _view_type: String = p.get("view_type", "form".to_string())?;
        let _options = p.remaining();
        // `arch, view = super()._get_view(view_id, view_type, **options)`;
        // the arch is an lxml element whose Rust shape is defined by
        // ir.ui.view (unit base-ir-ui-view), and the delegation below edits it
        // in place (`f.set('readonly', "parent_id != False")` on every field
        // of `_get_company_root_delegated_field_names()`).
        todo!("TODO(port): res_company.py:317 needs the arch/view shapes of ir.ui.view._get_view (unit base-ir-ui-view)")
    }
}

method! {
    /// `_search_display_name(self, operator, value)` (res_company.py:326,
    /// `@api.model`): with `user_preference` in the context, only the
    /// companies of the user are considered (browsed as superuser, otherwise
    /// record rules would hide the child companies of other branches).
    pub async fn company_search_display_name(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", "ilike".to_string())?;
        let value: Value = p.get("value", null)?;
        p.done()?;
        // `context.pop('user_preference', None)`
        let mut context = recs.env().context().clone();
        let user_preference = context.shift_remove("user_preference");
        let mut newself = recs.clone();
        let mut constraint = Domain::true_();
        if user_preference.is_some_and(|value| value.is_truthy()) {
            // We browse as superuser. Otherwise, the user would be able to
            // select only the currently visible companies (according to rules,
            // which are probably to allow to see the child companies) even if
            // she belongs to some other companies.
            let companies = recs.env().user().recs("company_ids").await?;
            let ids = companies.ids().iter().map(Id::to_value).collect::<Vec<_>>();
            constraint = Domain::condition("id", "in", Value::from_vec(ids));
            newself = newself.sudo(true);
        }
        // Python: `newself.with_context(context)` -- the popped copy replaces
        // the whole context (the positional-dict form of `with_context`)
        let newself = newself.with_context(ContextReplace(context));
        // Python: `super(ResCompany, newself)._search_display_name(operator, value)`
        let domain = cx.call_super(&newself, &[Value::from(operator), value], kwargs).await?;
        let domain = Domain::new(&ret_value(domain, "_search_display_name")?)?;
        Ok(Ret::Value(Value::from_vec(domain.and_(constraint).iter_legacy())))
    }
}

method! {
    /// `_compute_empty_company_details(self)` (res_company.py:343,
    /// `@api.depends('company_details')`).
    ///
    /// In recent change when an html field is empty a <p> balise remains with
    /// a <br> in it, but when company details is empty we want to put the
    /// info of the company.
    pub async fn company_compute_empty_company_details(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            let details = record.get("company_details").await?;
            // Python: `html2plaintext(record.company_details or '')`
            let text = odoo_tools::mail::html2plaintext(details.as_str(), None, true);
            record.set("is_company_details_empty", Value::from(text.is_empty())).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (res_company.py:350, `@api.model_create_multi`).
    pub async fn company_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let mut vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;

        // create missing partners
        let no_partner_indexes: Vec<usize> = vals_list
            .iter()
            .enumerate()
            // Python: `if vals.get('name') and not vals.get('partner_id')`
            .filter(|(_, vals)| {
                vals.get("name").is_some_and(|value| value.is_truthy())
                    && !vals.get("partner_id").is_some_and(|value| value.is_truthy())
            })
            .map(|(index, _)| index)
            .collect();
        if !no_partner_indexes.is_empty() {
            let mut partner_vals_list = Vec::with_capacity(no_partner_indexes.len());
            for &index in &no_partner_indexes {
                let vals = &vals_list[index];
                let val = |key: &str| vals.get(key).cloned().unwrap_or(null);
                partner_vals_list.push(vals! {
                    "name": val("name"),
                    "image_1920": val("logo"),
                    "email": val("email"),
                    "phone": val("phone"),
                    "website": val("website"),
                    "vat": val("vat"),
                    "country_id": val("country_id"),
                });
            }
            let partners = recs
                .model("res.partner")
                .with_context(vals! {"default_parent_id": false, "default_company_id": false})
                .create(partner_vals_list)
                .await?;
            // compute stored fields, for example address dependent fields
            partners.flush_model(None).await?;
            for (position, partner) in partners.iter().enumerate() {
                let Some(&index) = no_partner_indexes.get(position) else { continue };
                let Some(vals) = vals_list.get_mut(index) else { continue };
                let Some(object) = vals.as_object_mut() else { continue };
                object.insert("partner_id".to_string(), partner.id()?.to_value());
            }
        }

        for vals in vals_list.iter_mut() {
            // Copy delegated fields from root to branches
            // Python: `if parent := self.browse(vals.get('parent_id')):`
            let parent_ids = vals.get("parent_id").and_then(|value| Id::from_value(value).ok()).into_iter().collect::<Vec<_>>();
            let parent = recs.browse(parent_ids);
            if parent.is_empty() {
                continue;
            }
            let Some(object) = vals.as_object_mut() else { continue };
            for fname in root_delegated_field_names(recs).await? {
                if !object.contains_key(&fname) {
                    let field = recs.class().get_field(&fname)?.clone();
                    // Python: `vals.setdefault(fname, self._fields[fname].convert_to_write(parent[fname], parent))`
                    let value = field.convert_to_write(&parent.get(&fname).await?, &parent).await?;
                    object.insert(fname, value);
                }
            }
        }

        // Python mutates the caller's dicts in place before calling super();
        // the port passes the mutated copies on instead (see the status file).
        let res = cx.call_super(recs, &[Value::from_vec(vals_list)], kwargs).await?;
        let Ret::Records(companies) = res else {
            return Err(OdooError::internal("super().create did not return a recordset"));
        };

        // The write is made on the user to set it automatically in the multi
        // company group.
        if !companies.is_empty() {
            let users = recs.env().user() | recs.model("res.users").browse(odoo::init::SUPERUSER_ID);
            let links = companies
                .ids()
                .iter()
                .map(|id| Value::Tuple(vec![Value::Int(Command::Link.code()), id.to_value()]))
                .collect::<Vec<_>>();
            users.write(vals! {"company_ids": Value::from_vec(links)}).await?;
        }

        // Make sure that the selected currencies are enabled
        let currencies = companies.mapped_recs("currency_id").await?.sudo(true);
        let inactive = currencies
            .filtered(|currency| Box::pin(async move { Ok(!currency.get("active").await?.is_truthy()) }))
            .await?;
        inactive.set("active", true).await?;

        let companies_needs_l10n = companies.filtered_field("country_id").await?;
        if !companies_needs_l10n.is_empty() {
            companies_needs_l10n.call("install_l10n_modules", &[], &Object::new()).await?;
        }

        companies.call("_init_company_defaults", &[], &Object::new()).await?;
        Ok(Ret::Records(companies))
    }
}

method! {
    /// `write(self, vals)` (res_company.py:403).
    pub async fn company_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Value = p.get("vals", null)?;
        p.done()?;
        if vals.get("parent_id").is_some() {
            return Err(OdooError::user("The company hierarchy cannot be changed."));
        }

        if vals.get("currency_id").is_some_and(|value| value.is_truthy()) {
            let currency = recs
                .model("res.currency")
                .browse(vals.get("currency_id").and_then(Value::to_id).unwrap_or(0));
            if !currency.get("active").await?.is_truthy() {
                currency.write(vals! {"active": true}).await?;
            }
        }

        // computed before the write: afterwards, every company has the new country
        // Python: `(vals.get('country_id') and self.filtered(...)) or self.browse()`
        let companies_needs_l10n = if vals.get("country_id").is_some_and(|value| value.is_truthy()) {
            recs.filtered(|company| Box::pin(async move { Ok(!company.get("country_id").await?.is_truthy()) }))
                .await?
        } else {
            recs.browse(())
        };

        let res = cx.call_super(recs, args, kwargs).await?;

        if recs.ids().iter().any(Id::is_truthy)
            && CLEAR_ASSET_CACHE_ON_FIELDS.iter().any(|fname| vals.get(fname).is_some())
        {
            // this is used in the content of an asset (see
            // asset_styles_company_report) and thus needs to invalidate the
            // assets cache when this is changed
            recs.env().transaction().invalidate_ormcache("assets"); // not 100% it is useful a test is missing if it is the case
        }

        // Archiving a company should also archive all of its branches
        if matches!(vals.get("active"), Some(Value::Bool(false))) {
            recs.recs("child_ids").await?.set("active", false).await?;
        }

        for company in recs.iter() {
            // Copy modified delegated fields from root to branches
            let delegated = root_delegated_field_names(recs).await?;
            let mut changed: Vec<String> =
                delegated.iter().filter(|fname| vals.get(fname.as_str()).is_some()).cloned().collect();
            changed.sort();
            let parent = company.recs("parent_id").await?;
            if !changed.is_empty() && parent.is_empty() {
                let company_id = company.id()?.to_value();
                // Python: `self.sudo().search([('id', 'child_of', company.id), ('id', '!=', company.id)])`
                let domain = Domain::condition("id", "child_of", company_id.clone())
                    .and_(Domain::condition("id", "!=", company_id));
                let branches = recs.sudo(true).search(&Value::from_vec(domain.iter_legacy()), 0, None, None).await?;
                let mut changed_vals = Object::new();
                for fname in &changed {
                    let field = recs.class().get_field(fname)?.clone();
                    changed_vals.insert(
                        fname.clone(),
                        field.convert_to_write(&company.get(fname).await?, &branches).await?,
                    );
                }
                branches.write(changed_vals).await?;
            }
        }

        if !companies_needs_l10n.is_empty() {
            companies_needs_l10n.call("install_l10n_modules", &[], &Object::new()).await?;
        }

        // invalidate company cache to recompute address based on updated partner
        let company_address_fields = company_address_field_names(recs).await?;
        let company_address_fields_upd =
            company_address_fields.iter().any(|fname| vals.get(fname.as_str()).is_some());
        if company_address_fields_upd {
            let names: Vec<&str> = company_address_fields.iter().map(String::as_str).collect();
            recs.invalidate_model(Some(&names), false).await?;
        }
        Ok(res)
    }
}

method! {
    /// `_check_active(self)` (res_company.py:454, `@api.constrains('active')`).
    pub async fn company_check_active(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            if !company.get("active").await?.is_truthy() {
                let domain = Domain::condition("company_id", "=", company.id()?.to_value())
                    .and_(Domain::condition("active", "=", Value::from(true)));
                let company_active_users = recs.search_count(&Value::from_vec(domain.iter_legacy()), None).await?;
                if company_active_users != 0 {
                    let company_name = company.get("name").await?.to_string();
                    // You cannot disable companies with active users
                    return Err(OdooError::validation(format!(
                        "The company {company_name} cannot be archived because it is still used \
                         as the default company of {company_active_users} users."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_check_root_delegated_fields(self)` (res_company.py:471): a delegated
    /// field of a branch must keep the value of its root company.
    pub async fn company_check_root_delegated_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for company in recs.iter() {
            let parent = company.recs("parent_id").await?;
            if parent.is_empty() {
                continue;
            }
            for fname in root_delegated_field_names(recs).await? {
                let own = company.get(&fname).await?;
                let parent_value = parent.get(&fname).await?;
                if !own.py_eq(&parent_value) {
                    // Python: `self.env['ir.model.fields']._get("res.company", fname).field_description`
                    let field = ret_value(
                        recs.model("ir.model.fields")
                            .call("_get", &[v!("res.company"), Value::from(fname.as_str())], &Object::new())
                            .await?,
                        "_get",
                    )?;
                    let description = field.get("field_description").map(Value::to_string).unwrap_or_default();
                    return Err(OdooError::validation(format!(
                        "The {description} of a subsidiary must be the same as it's root company."
                    )));
                }
            }
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_main_company(self)` (res_company.py:480, `@api.model`).
    pub async fn company_get_main_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let main_company = match recs.sudo(true).env().ref_("base.main_company", false).await? {
            Some(found) => found,
            // Python: `except ValueError` -- the xml id does not exist; the
            // port asks `ref` not to raise instead
            None => recs.model("res.company").sudo(true).search(&v!([]), 0, Some(1), Some("id")).await?,
        };
        Ok(Ret::Records(main_company))
    }
}

method! {
    /// `__accessible_branches(self)` (res_company.py:489): the branches of
    /// this company that the current user can use.
    pub async fn company_accessible_branches(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;

        let mut accessible_branch_ids: Vec<i64> = Vec::new();
        let accessible = recs.env().companies().await?;
        let mut current = recs.sudo(true);
        while !current.is_empty() {
            let kept = current.intersect(&accessible)?;
            for id in kept.ids() {
                if let Some(id) = id.as_i64() {
                    accessible_branch_ids.push(id);
                }
            }
            current = current.recs("child_ids").await?;
        }

        if accessible_branch_ids.is_empty() && recs.env().uid() == odoo::init::SUPERUSER_ID {
            // Accessible companies will always be the same for super user when
            // called in a cron. Because of that, the intersection between them
            // and self might be empty. The super user anyway always has access
            // to all companies (as it bypasses the record rules), so we return
            // the current company in this case.
            return Ok(Ret::Value(Value::from_vec(recs.int_ids()?)));
        }

        Ok(Ret::Value(Value::from_vec(accessible_branch_ids)))
    }
}

method! {
    /// `_accessible_branches(self)` (res_company.py:508).
    pub async fn company_accessible_branches_recordset(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ids = ret_value(recs.call("__accessible_branches", &[], &Object::new()).await?, "__accessible_branches")?;
        let ids = ids.to_ids().ok_or_else(|| OdooError::internal("__accessible_branches did not return ids"))?;
        Ok(Ret::Records(recs.browse(ids)))
    }
}

method! {
    /// `_all_branches_selected(self)` (res_company.py:511): whether or all the
    /// branches of the companies in self are selected.
    ///
    /// Is ``True`` if all the branches, and only those, are selected. Can be
    /// used when some actions only make sense for whole companies regardless
    /// of the branches.
    pub async fn company_all_branches_selected(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let root_ids = recs.recs("root_id").await?.ids().iter().map(Id::to_value).collect::<Vec<_>>();
        let domain = Domain::condition("id", "child_of", Value::from_vec(root_ids));
        let selected = recs.sudo(true).search(&Value::from_vec(domain.iter_legacy()), 0, None, None).await?;
        Ok(Ret::Value(Value::from(*recs == selected)))
    }
}

method! {
    /// `action_all_company_branches(self)` (res_company.py:520): the window
    /// action listing the branches of the company.
    pub async fn company_action_all_company_branches(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let id = recs.id()?.to_value();
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Branches",
            "res_model": "res.company",
            "domain": v!([v!(["parent_id", "=", id.clone()])]),
            "context": v!({"active_test": false, "default_parent_id": id.clone()}),
            "views": v!([v!([false, "list"]), v!([false, "kanban"]), v!([false, "form"])]),
        })))
    }
}

method! {
    /// `_get_public_user(self)` (res_company.py:534): the public user of the
    /// company, created on the fly when it does not exist yet.
    pub async fn company_get_public_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        // We need sudo to be able to see public users from others companies too
        let group_public = recs
            .env()
            .ref_("base.group_public", true)
            .await?
            .ok_or_else(|| OdooError::internal("no record found for base.group_public"))?;
        let public_users = group_public
            .sudo(true)
            .with_context(vals! {"active_test": false})
            .recs("all_user_ids")
            .await?;
        let myself = recs.clone();
        let public_users_for_company = public_users
            .filtered(|user| {
                let myself = myself.clone();
                Box::pin(async move { Ok(user.recs("company_id").await? == myself) })
            })
            .await?;

        if !public_users_for_company.is_empty() {
            Ok(Ret::Records(public_users_for_company.at(0)?))
        } else {
            let public_user = recs
                .env()
                .ref_("base.public_user", true)
                .await?
                .ok_or_else(|| OdooError::internal("no record found for base.public_user"))?
                .sudo(true);
            let id = recs.id()?.to_value();
            let name = recs.get("name").await?.to_string();
            let copy = public_user
                .copy(Some(vals! {
                    "name": format!("Public user for {name}"),
                    "login": format!("public-user@company-{id}.com"),
                    "company_id": id.clone(),
                    // Python: `[(6, 0, [self.id])]` -- Command.set
                    "company_ids": v!([v!([6, 0, v!([id])])]),
                }))
                .await?;
            Ok(Ret::Records(copy))
        }
    }
}

method! {
    /// `_init_company_defaults(self)` (res_company.py:556): write ir.default
    /// entries for company_default_for fields that declare a default.
    ///
    /// The port's `FieldDef` cannot carry the `company_default_for` parameter
    /// (res_company.py:19), so no field can declare it and the loop below
    /// finds nothing -- like Python when no field declares the parameter.
    pub async fn company_init_company_defaults(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `for fname, field in self._fields.items(): if not
        // hasattr(field, 'company_default_for') or not field.default: continue`
        for _field in recs.class().fields.values() {
            // no ported field can carry the marker yet (see the status file)
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_get_zeep_cache__(self)` (res_company.py:568, `@ormcache('self.id',
    /// cache='stable')`): a cache bucket used by ``odoo.tools.zeep`` for
    /// XSDs/WSDLs.
    pub async fn company_get_zeep_cache(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(v!({})))
    }
}

method! {
    /// `_get_zeep_client__(self, url, *args, **kwargs)` (res_company.py:572):
    /// a Zeep Client which uses the ORM cache for XSDs/WSDLs.
    pub async fn company_get_zeep_client(_recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _url: String = p.get("url", String::new())?;
        let _rest = p.remaining();
        // Python builds a `zeep.Client` with a `ZeepOrmCache` transport cache;
        // the `zeep` SOAP client library has no Rust port.
        todo!("TODO(port): res_company.py:572 needs the `zeep` SOAP client library (third-party, no Rust port)")
    }
}

// ---------------------------------------------------------------------------
// `ZeepOrmCache` (res_company.py:581).
// ---------------------------------------------------------------------------

/// `ZeepOrmCache` (res_company.py:581): a Zeep cache for XSD/WSDL resources
/// backed by the ORM cache of the company. The `zeep` SOAP client library has
/// no Rust port; the cache bookkeeping is kept for the integrator.
pub struct ZeepOrmCache {
    company: Records,
}

impl ZeepOrmCache {
    /// `ZeepOrmCache(company)` (res_company.py:584).
    pub fn new(company: Records) -> ZeepOrmCache {
        ZeepOrmCache { company }
    }

    /// `add(self, url, content)` (res_company.py:587): store the resource.
    /// Python mutates the dict the ormcache holds in place
    /// (`self.company._get_zeep_cache__()[url] = content`); `Value` maps are
    /// cloned on read, so the port stores an updated copy through the
    /// ormcache write-back API (`OrmCache::add_value`).
    pub async fn add(&self, url: &str, content: Value) -> OdooResult<()> {
        let kwargs = Object::new();
        let cache = OrmCache::of_method(&self.company, "_get_zeep_cache__")?;
        // the dict as cached (`{}` when nothing is cached yet)
        let mut cached = Object::from_value(
            &cache.get_value(&self.company, &[], &kwargs, v!({})).await?,
        )?;
        cached.insert(url.to_string(), content);
        cache.add_value(&self.company, &[], &kwargs, Value::Object(cached)).await?;
        Ok(())
    }

    /// `get(self, url)` (res_company.py:590): the cached resource.
    pub async fn get(&self, url: &str) -> OdooResult<Value> {
        let cached = ret_value(
            self.company.call("_get_zeep_cache__", &[], &Object::new()).await?,
            "_get_zeep_cache__",
        )?;
        Ok(cached.get(url).cloned().unwrap_or(null))
    }
}
