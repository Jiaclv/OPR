//! Port of `odoo/addons/base_setup/models` (unit base_setup-mdl-ir_http):
//! `ir_http.py` (`IrHttp` extending `ir.http`), `kpi_provider.py`
//! (`KpiProvider`, the `kpi.provider` abstract model), `res_config_settings.py`
//! (`ResConfigSettings` extending `res.config.settings`) and `res_users.py`
//! (`ResUsers` extending `res.users`), in the order the Python
//! `models/__init__.py` imports them.
//!
//! Deviations documented in the status file: the `config_parameter` /
//! `implied_group` field attributes have no slot in `FieldDef` (the fields are
//! declared without them, like the web addon's settings extension); the
//! `default=lambda self: self.env.company` of `company_id` is the registered
//! `_default_company_id` method.

use std::sync::Arc;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldDef;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

// ---------------------------------------------------------------------------
// ir_http.py — `IrHttp(models.AbstractModel)`, `_inherit = 'ir.http'`
// ---------------------------------------------------------------------------

/// `ir.http` extension adding the `show_effect` flag to the session
/// information (`ir_http.py:6`).
pub struct IrHttp;

impl ModelDef for IrHttp {
    fn module(&self) -> &'static str {
        "base_setup"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["ir.http"]).abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        vec![Method::new("session_info", session_info)]
    }
}

odoo_orm::method! {
    /// `session_info(self)` (ir_http.py:9): the web session information, with
    /// `show_effect` for internal users.
    async fn session_info(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let mut result = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(result) => Object::from_value(&result)?,
            _ => return Err(OdooError::internal("ir.http.session_info() did not return a dict")),
        };
        // if self.env.user._is_internal():
        let internal = match recs.env().user().call("_is_internal", &[], &Object::new()).await? {
            Ret::Value(value) => value.is_truthy(),
            Ret::None => false,
            _ => return Err(OdooError::internal("res.users._is_internal() did not return a value")),
        };
        if internal {
            // result['show_effect'] = self.env['ir.config_parameter'].sudo()
            //     .get_bool('base_setup.show_effect')
            let show_effect = recs
                .model("ir.config_parameter")
                .sudo(true)
                .call("get_bool", &[v!("base_setup.show_effect")], &Object::new())
                .await?;
            let Ret::Value(show_effect) = show_effect else {
                return Err(OdooError::internal("ir.config_parameter.get_bool() did not return a value"));
            };
            result.insert("show_effect".into(), show_effect);
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

// ---------------------------------------------------------------------------
// kpi_provider.py — `KpiProvider(models.AbstractModel)`, `_name = 'kpi.provider'`
// ---------------------------------------------------------------------------

/// `kpi.provider`: the hook other modules override to add their own KPIs to
/// the databases list of the KPI controller (`kpi_provider.py:4`).
pub struct KpiProvider;

impl ModelDef for KpiProvider {
    fn module(&self) -> &'static str {
        "base_setup"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("kpi.provider") // _name
            .description("KPI Provider") // _description
            .abstract_()
    }

    fn methods(&self) -> Vec<Method> {
        // @api.model
        vec![Method::new("get_kpi_summary", get_kpi_summary).model()]
    }
}

odoo_orm::method! {
    /// `get_kpi_summary(self)` (kpi_provider.py:9), `@api.model`: other
    /// modules can override this method to add their own KPIs to the list.
    /// This method will be called by the databases module to retrieve the
    /// data displayed on the databases list.
    ///
    /// The return value shall be a list of dictionaries with the following
    /// keys:
    ///
    /// - id: a unique identifier for the KPI
    /// - type: the type of data (`integer` or `return_status`)
    /// - name: the translated name of the KPI, as displayable to the current
    ///   user
    /// - value: either the numeric value (for `type=integer`) or one of the
    ///   statuses (for `type=return_status`):
    ///   - late       one return of this type should have been done already
    ///   - longterm   the deadline of the closest uncompleted return is in
    ///                more than 3 months
    ///   - to_do      the deadline of the closest uncompleted return is in
    ///                less than 3 months
    ///   - to_submit  the closest uncompleted return is ready, but still
    ///                needs an action
    ///   - done       all of the forseeable returns are completed
    async fn get_kpi_summary(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let _ = recs;
        Ok(Ret::Value(v!([])))
    }
}

// ---------------------------------------------------------------------------
// res_config_settings.py — `ResConfigSettings(models.TransientModel)`
// ---------------------------------------------------------------------------

/// `res.config.settings` extension of `base_setup` (`res_config_settings.py:8`).
pub struct ResConfigSettings;

impl ModelDef for ResConfigSettings {
    fn module(&self) -> &'static str {
        "base_setup"
    }

    fn meta(&self) -> ModelMeta {
        // _inherit = 'res.config.settings', models.TransientModel
        ModelMeta::extending(&["res.config.settings"]).transient()
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            // company_id = fields.Many2one('res.company', string='Company',
            //     required=True, default=lambda self: self.env.company)
            FieldDef::many2one("company_id", "res.company")
                .string("Company")
                .required(true)
                .default("_default_company_id"),
            // is_root_company = fields.Boolean(compute='_compute_is_root_company')
            FieldDef::boolean("is_root_company").compute("_compute_is_root_company"),
            // module_base_import = fields.Boolean(
            //     "Allow users to import data from CSV/XLS/XLSX/ODS files")
            FieldDef::boolean("module_base_import")
                .string("Allow users to import data from CSV/XLS/XLSX/ODS files"),
            // module_google_calendar = fields.Boolean(
            //     string='Allow the users to synchronize their calendar  with Google Calendar')
            FieldDef::boolean("module_google_calendar")
                .string("Allow the users to synchronize their calendar  with Google Calendar"),
            // module_microsoft_calendar = fields.Boolean(
            //     string='Allow the users to synchronize their calendar with Outlook Calendar')
            FieldDef::boolean("module_microsoft_calendar")
                .string("Allow the users to synchronize their calendar with Outlook Calendar"),
            // module_auth_oauth = fields.Boolean(
            //     "Use external authentication providers (OAuth)")
            FieldDef::boolean("module_auth_oauth").string("Use external authentication providers (OAuth)"),
            // module_auth_ldap = fields.Boolean("LDAP Authentication")
            FieldDef::boolean("module_auth_ldap").string("LDAP Authentication"),
            // module_account_inter_company_rules = fields.Boolean("Manage Inter Company")
            FieldDef::boolean("module_account_inter_company_rules").string("Manage Inter Company"),
            // module_voip = fields.Boolean("Phone")
            FieldDef::boolean("module_voip").string("Phone"),
            // module_web_unsplash = fields.Boolean("Unsplash Image Library")
            FieldDef::boolean("module_web_unsplash").string("Unsplash Image Library"),
            // module_sms = fields.Boolean("SMS")
            FieldDef::boolean("module_sms").string("SMS"),
            // module_partner_autocomplete = fields.Boolean("Partner Autocomplete")
            FieldDef::boolean("module_partner_autocomplete").string("Partner Autocomplete"),
            // module_base_geolocalize = fields.Boolean("GeoLocalize")
            FieldDef::boolean("module_base_geolocalize").string("GeoLocalize"),
            // module_google_recaptcha = fields.Boolean("reCAPTCHA")
            FieldDef::boolean("module_google_recaptcha").string("reCAPTCHA"),
            // module_website_cf_turnstile = fields.Boolean("Cloudflare Turnstile")
            FieldDef::boolean("module_website_cf_turnstile").string("Cloudflare Turnstile"),
            // module_google_address_autocomplete = fields.Boolean(
            //     "Google Address Autocomplete")
            FieldDef::boolean("module_google_address_autocomplete").string("Google Address Autocomplete"),
            // report_footer = fields.Html(related="company_id.report_footer",
            //     string='Custom Report Footer',
            //     help="Footer text displayed at the bottom of all reports.",
            //     readonly=False)
            FieldDef::html("report_footer")
                .related("company_id.report_footer")
                .string("Custom Report Footer")
                .help("Footer text displayed at the bottom of all reports.")
                .readonly(false),
            // group_multi_currency = fields.Boolean(string='Multi-Currencies',
            //     implied_group='base.group_multi_currency',
            //     help="Allows to work in a multi currency environment")
            // Deviation: the `implied_group` attribute has no slot in
            // `FieldDef` — the field is declared without it.
            FieldDef::boolean("group_multi_currency")
                .string("Multi-Currencies")
                .help("Allows to work in a multi currency environment"),
            // external_report_layout_id = fields.Many2one(
            //     related="company_id.external_report_layout_id") — the comodel
            // is the one the related chain resolves to.
            FieldDef::many2one("external_report_layout_id", "ir.ui.view")
                .related("company_id.external_report_layout_id"),
            // show_effect = fields.Boolean(string="Show Effect",
            //     config_parameter='base_setup.show_effect')
            // Deviation: the `config_parameter` attribute has no slot in
            // `FieldDef` — the field is declared without it.
            FieldDef::boolean("show_effect").string("Show Effect"),
            // company_count = fields.Integer('Number of Companies',
            //     compute="_compute_company_count")
            FieldDef::integer("company_count")
                .string("Number of Companies")
                .compute("_compute_company_count"),
            // active_user_count = fields.Integer('Number of Active Users',
            //     compute="_compute_active_user_count")
            FieldDef::integer("active_user_count")
                .string("Number of Active Users")
                .compute("_compute_active_user_count"),
            // language_count = fields.Integer('Number of Languages',
            //     compute="_compute_language_count")
            FieldDef::integer("language_count")
                .string("Number of Languages")
                .compute("_compute_language_count"),
            // company_name = fields.Char(related="company_id.display_name",
            //     string="Company Name")
            FieldDef::char("company_name").related("company_id.display_name").string("Company Name"),
            // company_informations = fields.Text(compute="_compute_company_informations")
            FieldDef::text("company_informations").compute("_compute_company_informations"),
            // company_country_code = fields.Char(related="company_id.country_id.code",
            //     string="Company Country Code", readonly=True)
            FieldDef::char("company_country_code")
                .related("company_id.country_id.code")
                .string("Company Country Code")
                .readonly(true),
            // company_country_group_codes = fields.Json(
            //     related="company_id.country_id.country_group_codes")
            FieldDef::json("company_country_group_codes").related("company_id.country_id.country_group_codes"),
            // profiling_enabled_until = fields.Datetime("Profiling enabled until",
            //     config_parameter='base.profiling_enabled_until')
            // Deviation: the `config_parameter` attribute has no slot in
            // `FieldDef` — the field is declared without it.
            FieldDef::datetime("profiling_enabled_until").string("Profiling enabled until"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("open_company", open_company),
            Method::new("open_new_user_default_groups", open_new_user_default_groups),
            // @api.model
            Method::new("_prepare_report_view_action", _prepare_report_view_action).model(),
            Method::new("edit_external_header", edit_external_header),
            // @api.depends('company_id')
            Method::new("_compute_company_count", _compute_company_count).depends(&["company_id"]),
            // @api.depends('company_id')
            Method::new("_compute_active_user_count", _compute_active_user_count).depends(&["company_id"]),
            // @api.depends('company_id')
            Method::new("_compute_language_count", _compute_language_count).depends(&["company_id"]),
            // @api.depends('company_id')
            Method::new("_compute_company_informations", _compute_company_informations)
                .depends(&["company_id"]),
            // @api.depends('company_id')
            Method::new("_compute_is_root_company", _compute_is_root_company).depends(&["company_id"]),
            // the `default=lambda self: self.env.company` of company_id
            Method::new("_default_company_id", _default_company_id).model(),
        ]
    }
}

odoo_orm::method! {
    /// `_default_company_id(self)` — the `default=lambda self: self.env.company`
    /// of `company_id` (`res_config_settings.py:12`), as a registered method
    /// (the calling convention cannot carry a lambda).
    async fn _default_company_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        Ok(Ret::Records(recs.env().company().await?))
    }
}

odoo_orm::method! {
    /// `open_company(self)` (res_config_settings.py:45): the form of the
    /// current company.
    async fn open_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        let company = recs.env().company().await?;
        // 'res_id': self.env.company.id
        let res_id = company.ids().first().map(Id::to_value).unwrap_or(null);
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "My Company",
            "view_mode": "form",
            "res_model": "res.company",
            "res_id": res_id,
            "target": "current",
        })))
    }
}

odoo_orm::method! {
    /// `open_new_user_default_groups(self)` (res_config_settings.py:55): the
    /// form of the default group of new users, creating the group (and its
    /// xml id) when it does not exist.
    async fn open_new_user_default_groups(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // default_group = self.env.ref('base.default_user_group',
        //     raise_if_not_found=False)
        let mut default_group = recs.env().ref_("base.default_user_group", false).await?;
        if default_group.as_ref().is_none_or(|group| group.is_empty()) {
            let groups = recs.model("res.groups").create(vec![vals! {
                "name": "Default access for new users",
            }])
            .await?;
            recs.model("ir.model.data").create(vec![vals! {
                "name": "default_user_group",
                "module": "base",
                "res_id": groups.ids().first().map(Id::to_value).unwrap_or(null),
                "model": "res.groups",
                "noupdate": true,
            }])
            .await?;
            default_group = Some(groups);
        }
        let default_group = default_group
            .ok_or_else(|| OdooError::internal("base.default_user_group could not be found nor created"))?;
        // 'views': [(self.env.ref('base.view_default_groups_form').id, 'form')]
        let view = recs
            .env()
            .ref_("base.view_default_groups_form", true)
            .await?
            .ok_or_else(|| OdooError::missing("base.view_default_groups_form not found"))?;
        let views = v!([v!([view.ids().first().map(Id::to_value).unwrap_or(null), "form"])]);
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "name": "Edit new user default group",
            "view_mode": "form",
            "res_model": "res.groups",
            "res_id": default_group.ids().first().map(Id::to_value).unwrap_or(null),
            "views": views,
            "target": "new",
        })))
    }
}

odoo_orm::method! {
    /// `_prepare_report_view_action(self, template)` (res_config_settings.py:79),
    /// `@api.model`: the form action of the report layout view ``template``.
    async fn _prepare_report_view_action(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let template: String = p.get("template", String::new())?;
        p.done()?;
        // template_id = self.env.ref(template)
        let template_id = recs
            .env()
            .ref_(&template, true)
            .await?
            .ok_or_else(|| OdooError::missing(format!("{template} not found")))?;
        Ok(Ret::Value(v!({
            "type": "ir.actions.act_window",
            "res_model": "ir.ui.view",
            "view_mode": "form",
            "res_id": template_id.ids().first().map(Id::to_value).unwrap_or(null),
        })))
    }
}

odoo_orm::method! {
    /// `edit_external_header(self)` (res_config_settings.py:88): the form
    /// action of the selected external report layout, `False` when none is
    /// selected.
    async fn edit_external_header(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // if not self.external_report_layout_id: return False
        let layout = recs.get("external_report_layout_id").await?;
        if !layout.is_truthy() {
            return Ok(Ret::Value(v!(false)));
        }
        // return self._prepare_report_view_action(self.external_report_layout_id.key)
        let key = recs.recs("external_report_layout_id").await?.get("key").await?;
        let ret = recs.call("_prepare_report_view_action", &[key], &Object::new()).await?;
        match ret {
            Ret::Value(value) => Ok(Ret::Value(value)),
            _ => Err(OdooError::internal(
                "_prepare_report_view_action() did not return an action dict",
            )),
        }
    }
}

/// The `informations` string of `_compute_company_informations`
/// (res_config_settings.py:114-125), as a pure function of the company field
/// values (each one truthy or falsy, like the Python conditions).
fn company_informations_string(
    street: &Value,
    street2: &Value,
    zip: &Value,
    city: &Value,
    state_display_name: &Value,
    country_display_name: &Value,
    vat_label: &Value,
    vat: &Value,
) -> String {
    // informations = '%s\n' % self.company_id.street if self.company_id.street else ''
    let mut informations = if street.is_truthy() { format!("{street}\n") } else { String::new() };
    // informations += '%s\n' % self.company_id.street2 if self.company_id.street2 else ''
    if street2.is_truthy() {
        informations.push_str(&format!("{street2}\n"));
    }
    // informations += '%s' % self.company_id.zip if self.company_id.zip else ''
    if zip.is_truthy() {
        informations.push_str(&format!("{zip}"));
    }
    // informations += '\n' if self.company_id.zip and not self.company_id.city else ''
    if zip.is_truthy() && !city.is_truthy() {
        informations.push('\n');
    }
    // informations += ' - ' if self.company_id.zip and self.company_id.city else ''
    if zip.is_truthy() && city.is_truthy() {
        informations.push_str(" - ");
    }
    // informations += '%s\n' % self.company_id.city if self.company_id.city else ''
    if city.is_truthy() {
        informations.push_str(&format!("{city}\n"));
    }
    // informations += '%s\n' % self.company_id.state_id.display_name if self.company_id.state_id else ''
    if state_display_name.is_truthy() {
        informations.push_str(&format!("{state_display_name}\n"));
    }
    // informations += '%s' % self.company_id.country_id.display_name if self.company_id.country_id else ''
    if country_display_name.is_truthy() {
        informations.push_str(&format!("{country_display_name}"));
    }
    // vat_display = self.company_id.country_id.vat_label or _('VAT')
    // vat_display = '\n' + vat_display + ': '
    let vat_display = if vat_label.is_truthy() { vat_label.to_string() } else { "VAT".to_string() };
    let vat_display = format!("\n{vat_display}: ");
    // informations += '%s %s' % (vat_display, self.company_id.vat) if self.company_id.vat else ''
    if vat.is_truthy() {
        informations.push_str(&format!("{vat_display} {vat}"));
    }
    informations
}

odoo_orm::method! {
    /// `_compute_company_informations(self)` (res_config_settings.py:114),
    /// `@api.depends('company_id')`: the postal address block of the company.
    ///
    /// NOTE: These fields depend on the context, if we want them to be
    /// computed we have to make them depend on a field. This is because we
    /// are on a TransientModel.
    #[allow(non_snake_case)]
    async fn _compute_company_informations(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // Python reads `self.company_id` once, outside the record loop (a
        // multi-record recordset raises there, like `recs` here).
        let company = recs.recs("company_id").await?;
        let street = company.get("street").await?;
        let street2 = company.get("street2").await?;
        let zip = company.get("zip").await?;
        let city = company.get("city").await?;
        // self.company_id.state_id.display_name
        let state = if company.get("state_id").await?.is_truthy() {
            company.recs("state_id").await?.get("display_name").await?
        } else {
            null
        };
        let country = if company.get("country_id").await?.is_truthy() {
            company.recs("country_id").await?
        } else {
            company.env().model("res.country")
        };
        let country_display_name = if country.is_empty() { null } else { country.get("display_name").await? };
        let vat_label = if country.is_empty() { null } else { country.get("vat_label").await? };
        let vat = company.get("vat").await?;
        let informations = company_informations_string(
            &street,
            &street2,
            &zip,
            &city,
            &state,
            &country_display_name,
            &vat_label,
            &vat,
        );
        for record in recs.iter() {
            record.set("company_informations", informations.clone()).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_company_count(self)` (res_config_settings.py:96),
    /// `@api.depends('company_id')`: the number of companies of the database.
    #[allow(non_snake_case)]
    async fn _compute_company_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // company_count = self.env['res.company'].sudo().search_count([])
        let company_count =
            recs.model("res.company").sudo(true).search_count(&v!([]), None).await?;
        for record in recs.iter() {
            record.set("company_count", company_count).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_active_user_count(self)` (res_config_settings.py:102),
    /// `@api.depends('company_id')`: the number of active internal users.
    #[allow(non_snake_case)]
    async fn _compute_active_user_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // active_user_count = self.env['res.users'].sudo().search_count(
        //     [('share', '=', False)])
        let active_user_count = recs
            .model("res.users")
            .sudo(true)
            .search_count(&v!([v!(["share", "=", false])]), None)
            .await?;
        for record in recs.iter() {
            record.set("active_user_count", active_user_count).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_language_count(self)` (res_config_settings.py:108),
    /// `@api.depends('company_id')`: the number of installed languages.
    #[allow(non_snake_case)]
    async fn _compute_language_count(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        // language_count = len(self.env['res.lang'].get_installed())
        let installed = recs.model("res.lang").call("get_installed", &[], &Object::new()).await?;
        let Ret::Value(installed) = installed else {
            return Err(OdooError::internal("res.lang.get_installed() did not return a value"));
        };
        let language_count = installed.as_slice().unwrap_or_default().len();
        for record in recs.iter() {
            record.set("language_count", language_count).await?;
        }
        Ok(Ret::None)
    }
}

odoo_orm::method! {
    /// `_compute_is_root_company(self)` (res_config_settings.py:131),
    /// `@api.depends('company_id')`: whether the company has no parent.
    #[allow(non_snake_case)]
    async fn _compute_is_root_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let p = Params::new(args, kwargs);
        p.done()?;
        for record in recs.iter() {
            // record.is_root_company = not record.company_id.parent_id
            let parent = record.recs("company_id").await?.get("parent_id").await?;
            record.set("is_root_company", !parent.is_truthy()).await?;
        }
        Ok(Ret::None)
    }
}

// ---------------------------------------------------------------------------
// res_users.py — `ResUsers(models.Model)`, `_inherit = 'res.users'`
// ---------------------------------------------------------------------------

/// `res.users` extension of `base_setup` (`res_users.py:9`).
pub struct ResUsers;

impl ModelDef for ResUsers {
    fn module(&self) -> &'static str {
        "base_setup"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::extending(&["res.users"])
    }

    fn methods(&self) -> Vec<Method> {
        // @api.model
        vec![Method::new("web_create_users", web_create_users).model()]
    }
}

/// `set(emails) - set(existing)` in insertion order (Python:
/// `set(emails) - set(deactivated_users.mapped('email'))` — the Python set
/// order is arbitrary; the port keeps first-occurrence order, like the mail
/// units do for their recipient sets).
fn set_difference_in_order(emails: &[String], existing: &[Value]) -> Vec<String> {
    let mut new_emails: Vec<String> = Vec::new();
    for email in emails {
        let is_new = !new_emails.iter().any(|seen| seen == email)
            && !existing.iter().any(|seen| seen.as_str() == Some(email.as_str()));
        if is_new {
            new_emails.push(email.clone());
        }
    }
    new_emails
}

odoo_orm::method! {
    /// `web_create_users(self, emails)` (res_users.py:13), `@api.model`:
    /// create a user per email, reactivating the deactivated users first.
    async fn web_create_users(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let emails: Vec<String> = p.get("emails", Vec::new())?;
        p.done()?;
        // emails_normalized = [tools.mail.parse_contact_from_email(email)[1]
        //     for email in emails]
        let emails_normalized: Vec<String> = emails
            .iter()
            .map(|email| odoo_tools::mail::parse_contact_from_email(Some(email.as_str())).1)
            .collect();

        // if 'email_normalized' not in self._fields:
        //     raise UserError(self.env._(
        //         "You have to install the Discuss application to use this feature."))
        if recs.class().field("email_normalized").is_none() {
            return Err(OdooError::user(
                "You have to install the Discuss application to use this feature.",
            ));
        }

        // Reactivate already existing users if needed
        // deactivated_users = self.with_context(active_test=False).search([
        //     ('active', '=', False),
        //     '|', ('login', 'in', emails + emails_normalized),
        //          ('email_normalized', 'in', emails_normalized)])
        let logins_value = Value::from_vec(
            emails.iter().chain(emails_normalized.iter()).map(|email| Value::from(email.as_str())).collect::<Vec<_>>(),
        );
        let normalized_value = Value::from_vec(
            emails_normalized.iter().map(|email| Value::from(email.as_str())).collect::<Vec<_>>(),
        );
        let deactivated_users = recs
            .with_context(vals! {"active_test": false})
            .search(
                &v!([
                    v!(["active", "=", false]),
                    v!(["|", v!(["login", "in", logins_value]), v!(["email_normalized", "in", normalized_value])]),
                ]),
                0,
                None,
                None,
            )
            .await?;
        for user in deactivated_users.iter() {
            user.set("active", true).await?;
        }
        // done = deactivated_users.mapped('email_normalized')
        let done = deactivated_users.mapped("email_normalized").await?;

        // new_emails = set(emails) - set(deactivated_users.mapped('email'))
        let existing_emails = deactivated_users.mapped("email").await?;
        let new_emails = set_difference_in_order(&emails, &existing_emails);

        // Process new email addresses : create new users
        for email in new_emails {
            let (name, email_normalized) = odoo_tools::mail::parse_contact_from_email(Some(email.as_str()));
            if done.iter().any(|seen| seen.as_str() == Some(email_normalized.as_str())) {
                continue;
            }
            let default_values = vals! {
                "login": email_normalized.clone(),
                "name": if name.is_empty() { email_normalized.clone() } else { name },
                "email": email_normalized.clone(),
                "active": true,
            };
            recs.with_context(vals! {"signup_valid": true}).create(vec![default_values]).await?;
        }

        Ok(Ret::Value(v!(true)))
    }
}

// ---------------------------------------------------------------------------
// defs()
// ---------------------------------------------------------------------------

/// The classes of this unit, in the order the Python `models/__init__.py`
/// imports the files (ir_http, kpi_provider, res_config_settings, res_users),
/// for `models::all()`.
pub fn defs() -> Vec<Arc<dyn ModelDef>> {
    vec![
        Arc::new(IrHttp),
        Arc::new(KpiProvider),
        Arc::new(ResConfigSettings),
        Arc::new(ResUsers),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `defs()` lists the four classes of the unit in the import order of the
    /// Python `models/__init__.py`, with the Python metas.
    #[test]
    fn defs_lists_the_four_classes_in_python_order() {
        let defs = defs();
        let names: Vec<Option<String>> = defs.iter().map(|def| def.meta().name.clone()).collect();
        assert_eq!(
            names,
            vec![
                None, // _inherit = 'ir.http', no _name
                Some("kpi.provider".to_string()),
                None, // _inherit = 'res.config.settings', no _name
                None, // _inherit = 'res.users', no _name
            ]
        );
        let inherit_of = |index: usize| defs[index].meta().inherit.clone();
        assert_eq!(inherit_of(0), vec!["ir.http".to_string()]);
        assert_eq!(inherit_of(1), Vec::<String>::new());
        assert_eq!(inherit_of(2), vec!["res.config.settings".to_string()]);
        assert_eq!(inherit_of(3), vec!["res.users".to_string()]);
        // the model kinds
        assert!(defs[0].meta().abstract_);
        assert!(defs[1].meta().abstract_);
        assert!(!defs[0].meta().transient);
        assert!(defs[2].meta().transient);
        assert!(!defs[3].meta().transient);
        // every def belongs to this addon
        for def in &defs {
            assert_eq!(def.module(), "base_setup");
        }
        // _description of the defined model
        assert_eq!(defs[1].meta().description.as_deref(), Some("KPI Provider"));
    }

    /// The fields of the settings extension, in the Python declaration order,
    /// with their types, relations and the notable parameters.
    #[test]
    fn settings_fields_match_the_python_declarations() {
        let fields = ResConfigSettings.fields();
        let names: Vec<&str> = fields.iter().map(|field| field.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "company_id",
                "is_root_company",
                "module_base_import",
                "module_google_calendar",
                "module_microsoft_calendar",
                "module_auth_oauth",
                "module_auth_ldap",
                "module_account_inter_company_rules",
                "module_voip",
                "module_web_unsplash",
                "module_sms",
                "module_partner_autocomplete",
                "module_base_geolocalize",
                "module_google_recaptcha",
                "module_website_cf_turnstile",
                "module_google_address_autocomplete",
                "report_footer",
                "group_multi_currency",
                "external_report_layout_id",
                "show_effect",
                "company_count",
                "active_user_count",
                "language_count",
                "company_name",
                "company_informations",
                "company_country_code",
                "company_country_group_codes",
                "profiling_enabled_until",
            ]
        );
        let field_of = |name: &str| fields.iter().find(|field| field.name == name).expect("field");
        // company_id: required m2o with the env.company default
        let company_id = field_of("company_id");
        assert_eq!(company_id.ty, odoo_orm::fields::FieldType::Many2one);
        assert_eq!(company_id.comodel(), Some("res.company"));
        assert_eq!(company_id.required, Some(true));
        assert_eq!(company_id.default.as_ref().and_then(|spec| spec.as_name()), Some("_default_company_id"));
        // computed fields
        for (name, compute) in [
            ("is_root_company", "_compute_is_root_company"),
            ("company_count", "_compute_company_count"),
            ("active_user_count", "_compute_active_user_count"),
            ("language_count", "_compute_language_count"),
            ("company_informations", "_compute_company_informations"),
        ] {
            let field = field_of(name);
            assert_eq!(
                field.compute.as_ref().and_then(|spec| spec.as_name()),
                Some(compute),
                "{name}"
            );
        }
        // related fields
        for (name, related) in [
            ("report_footer", "company_id.report_footer"),
            ("external_report_layout_id", "company_id.external_report_layout_id"),
            ("company_name", "company_id.display_name"),
            ("company_country_code", "company_id.country_id.code"),
            ("company_country_group_codes", "company_id.country_id.country_group_codes"),
        ] {
            let field = field_of(name);
            assert_eq!(field.related.as_deref(), Some(related), "{name}");
        }
        assert_eq!(field_of("report_footer").readonly, Some(false));
        assert_eq!(field_of("company_country_code").readonly, Some(true));
        // the module_ booleans carry their labels
        assert_eq!(
            field_of("module_base_import").string.as_deref(),
            Some("Allow users to import data from CSV/XLS/XLSX/ODS files")
        );
        assert_eq!(field_of("module_voip").string.as_deref(), Some("Phone"));
        assert_eq!(field_of("profiling_enabled_until").string.as_deref(), Some("Profiling enabled until"));
        // the methods, in the Python file order
        let methods = ResConfigSettings.methods();
        let names: Vec<&str> = methods.iter().map(|method| method.name).collect();
        assert_eq!(
            names,
            vec![
                "open_company",
                "open_new_user_default_groups",
                "_prepare_report_view_action",
                "edit_external_header",
                "_compute_company_count",
                "_compute_active_user_count",
                "_compute_language_count",
                "_compute_company_informations",
                "_compute_is_root_company",
                "_default_company_id",
            ]
        );
        // @api.model on _prepare_report_view_action, @api.depends on the computes
        let model_methods: Vec<&str> =
            methods.iter().filter(|m| m.flags.model).map(|m| m.name).collect();
        assert_eq!(model_methods, vec!["_prepare_report_view_action", "_default_company_id"]);
        for name in [
            "_compute_company_count",
            "_compute_active_user_count",
            "_compute_language_count",
            "_compute_company_informations",
            "_compute_is_root_company",
        ] {
            let method = methods.iter().find(|m| m.name == name).expect("method");
            assert_eq!(method.flags.depends, vec!["company_id".to_string()], "{name}");
        }
    }

    /// The method registrations of the other three classes.
    #[test]
    fn other_classes_register_their_methods() {
        assert_eq!(IrHttp.methods().iter().map(|m| m.name).collect::<Vec<_>>(), ["session_info"]);
        assert!(!IrHttp.methods()[0].flags.model);
        let kpi = KpiProvider.methods();
        assert_eq!(kpi.iter().map(|m| m.name).collect::<Vec<_>>(), ["get_kpi_summary"]);
        assert!(kpi[0].flags.model, "get_kpi_summary is @api.model");
        assert_eq!(ResUsers.methods().iter().map(|m| m.name).collect::<Vec<_>>(), ["web_create_users"]);
        assert!(ResUsers.methods()[0].flags.model, "web_create_users is @api.model");
    }

    /// The `informations` string of `_compute_company_informations`, compared
    /// with the Python conditional formatting.
    #[test]
    fn company_informations_string_shapes() {
        let v = Value::from;
        let none = null;
        // every part filled
        assert_eq!(
            company_informations_string(
                &v("1 rue Louvre"), &v("apt 3"), &v("75001"), &v("Paris"), &v("Île-de-France"),
                &v("France"), &v("Numéro de TVA"), &v("FR12345678901"),
            ),
            "1 rue Louvre\napt 3\n75001 - Paris\nÎle-de-France\nFrance\nNuméro de TVA:  FR12345678901",
        );
        // no street2, no state
        assert_eq!(
            company_informations_string(
                &v("Main St 1"), &none, &v("12345"), &v("Springfield"), &none, &v("United States"),
                &none, &v("US123"),
            ),
            "Main St 1\n12345 - Springfield\nUnited States\nVAT:  US123",
        );
        // zip without city: '\n' after the zip
        assert_eq!(
            company_informations_string(&v("Main St 1"), &none, &v("12345"), &none, &none, &none, &none, &none),
            "Main St 1\n12345\n",
        );
        // nothing at all (and a falsy vat): the empty string
        assert_eq!(
            company_informations_string(&none, &none, &none, &none, &none, &none, &none, &none),
            "",
        );
        // a country without a street: only the country name and the vat
        assert_eq!(
            company_informations_string(&none, &none, &none, &none, &none, &v("Belgium"), &v("BTW"), &v("BE0123")),
            "Belgium\nBTW:  BE0123",
        );
        // falsy values read as empty parts (Python: `if self.company_id.street else ''`)
        assert_eq!(
            company_informations_string(&v(""), &v(""), &v(""), &v(""), &none, &none, &none, &v("")),
            "",
        );
    }

    /// `set_difference_in_order` stands in for
    /// `set(emails) - set(deactivated_users.mapped('email'))`.
    #[test]
    fn new_emails_follow_the_set_difference() {
        let existing = vec![Value::from("a@x.com"), Value::from("b@x.com")];
        // new inputs keep their order; existing ones drop; duplicates dedup
        assert_eq!(
            set_difference_in_order(
                &["a@x.com".into(), "c@x.com".into(), "d@x.com".into(), "c@x.com".into()],
                &existing,
            ),
            vec!["c@x.com".to_string(), "d@x.com".to_string()],
        );
        // everything filtered out
        assert_eq!(set_difference_in_order(&["a@x.com".into()], &existing), Vec::<String>::new());
        // nothing existing
        assert_eq!(
            set_difference_in_order(&["z@x.com".into()], &[]),
            vec!["z@x.com".to_string()],
        );
    }
}
