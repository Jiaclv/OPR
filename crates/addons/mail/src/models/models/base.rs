//! Port of the `Base` model of `odoo/addons/mail/models/models.py` (unit
//! mail-mdl-models): the abstract extension of `base` every model inherits,
//! its ORM overrides (`_flush`, `with_user`, `unlink`), the access-operation
//! mapping and the fields helpers (`_mail_get_*`). The recipients machinery,
//! the reply-to computation and the small tools live in the sibling modules
//! `base_messaging`, `base_gateway` and `base_tools`.

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::fields::FieldType;
use odoo_orm::identifiers::Id;
use odoo_orm::method;
use odoo_orm::method::Method;
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::ret_value;

/// `class Base(models.AbstractModel)` (models.py:22): the extension of
/// `base` bringing the mail helpers to every model.
pub struct Base;

impl Base {
    /// `_mail_defaults_to_email = False` (models.py:24): models may set it to
    /// True to prioritize the email fields over the partners when computing
    /// the default recipients (see `_message_get_default_recipients`).
    pub const MAIL_DEFAULTS_TO_EMAIL: bool = false;
}

impl ModelDef for Base {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        // `_inherit = 'base'`, no `_name`: a pure extension.
        ModelMeta::extending(&["base"]).abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<odoo_orm::fields::FieldDef> {
        // the class declares no field
        Vec::new()
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            Method::new("_flush", _flush),
            Method::new("with_user", with_user),
            Method::new(
                "_additional_allowed_keys_properties_definition",
                _additional_allowed_keys_properties_definition,
            ),
            Method::new("unlink", unlink),
            // @api.model
            Method::new(
                "_mail_get_operation_for_mail_message_operation",
                _mail_get_operation_for_mail_message_operation,
            )
            .model(),
            Method::new("_mail_get_alias_domains", _mail_get_alias_domains),
            // @api.model
            Method::new("_mail_get_company_field", _mail_get_company_field).model(),
            Method::new("_mail_get_companies", _mail_get_companies),
            Method::new("_mail_get_customer", _mail_get_customer),
            // @api.model
            Method::new("_mail_get_partner_fields", _mail_get_partner_fields).model(),
            Method::new("mail_get_partner_fields", mail_get_partner_fields),
            Method::new("_mail_get_partners", _mail_get_partners),
            // @api.model
            Method::new("_mail_get_primary_email_field", _mail_get_primary_email_field).model(),
            Method::new("_mail_get_primary_email", _mail_get_primary_email),
            // @api.model
            Method::new("mail_allowed_qweb_expressions", mail_allowed_qweb_expressions).model(),
            // === RECIPIENTS MAIL FEATURES (base_messaging.rs) ===
            Method::new(
                "_message_add_default_recipients",
                super::base_messaging::_message_add_default_recipients,
            ),
            Method::new(
                "_message_get_default_recipients",
                super::base_messaging::_message_get_default_recipients,
            ),
            Method::new(
                "_message_add_suggested_recipients",
                super::base_messaging::_message_add_suggested_recipients,
            ),
            // @api.model
            Method::new(
                "_message_get_suggested_recipients_batch",
                super::base_messaging::_message_get_suggested_recipients_batch,
            )
            .model(),
            Method::new("_sort_suggested_messages", super::base_messaging::_sort_suggested_messages),
            Method::new(
                "_message_get_suggested_recipients",
                super::base_messaging::_message_get_suggested_recipients,
            ),
            // === GATEWAY: NOTIFICATION (base_gateway.rs) ===
            Method::new("_notify_get_reply_to", super::base_gateway::_notify_get_reply_to),
            Method::new("_notify_get_reply_to_batch", super::base_gateway::_notify_get_reply_to_batch),
            Method::new(
                "_notify_get_reply_to_formatted_email",
                super::base_gateway::_notify_get_reply_to_formatted_email,
            ),
            Method::new("_alias_get_error", super::base_gateway::_alias_get_error),
            // === ACTIVITY / DISCUSS ===
            // @api.model
            Method::new("_get_default_activity_view", super::base_tools::_get_default_activity_view)
                .model(),
            Method::new("_mail_get_message_subtypes", super::base_gateway::_mail_get_message_subtypes),
            Method::new("_store_model_name_fields", super::base_gateway::_store_model_name_fields),
            // === GATEWAY: NOTIFICATION (base_gateway.rs) ===
            Method::new(
                "_notify_by_email_get_headers",
                super::base_gateway::_notify_by_email_get_headers,
            ),
            // === TOOLS (base_tools.rs) ===
            Method::new("_get_html_link", super::base_tools::_get_html_link),
            Method::new("_get_html_link_with_href", super::base_tools::_get_html_link_with_href),
            // @api.model
            Method::new("_get_backend_root_menu_ids", super::base_tools::_get_backend_root_menu_ids)
                .model(),
            Method::new("_find_value_from_field_path", super::base_tools::_find_value_from_field_path),
            Method::new("_mail_get_timezone", super::base_tools::_mail_get_timezone),
        ]
    }
}

// ---------------------------------------------------------------------------
// The mail class attributes
// ---------------------------------------------------------------------------

/// `getattr(self, attr, default)` for the mail class attributes
/// (`_mail_post_access`, `_primary_email`, `_mail_defaults_to_email`): Python
/// resolves them on the registry class, through the MRO (`mail.thread` sets
/// `_mail_post_access = 'write'` / `_primary_email = 'email'`, `Base` sets
/// `_mail_defaults_to_email = False`, and many models override them). The
/// port's `ModelMeta` has no slot for class attributes yet, so the lookup
/// cannot be implemented: every reader of these attributes goes through this
/// single call site (see the unit status file).
pub(crate) fn mail_class_attr(recs: &Records, attr: &str, default: Value) -> OdooResult<Value> {
    let _ = (recs, attr, default);
    todo!("TODO(port): models.py reads the class attribute self.{attr}, which the port's ModelMeta has no slot for (needs an ORM class-attributes map)")
}

// ---------------------------------------------------------------------------
// ORM
// ---------------------------------------------------------------------------

method! {
    /// `_flush(self)` (models.py:30): notify the discuss Store version of the
    /// fields about to be written, then flush as usual.
    ///
    /// TODO(port): the body needs `mail.tools.discuss.StoreVersion.ensure_version`
    /// and `store_version.mark_field_as_written` (the discuss Store tool,
    /// mail/tools/discuss.py, is not ported yet — the mail tools unit); the
    /// dirty-field bookkeeping (`self.env._field_dirty`) reads
    /// `Environment::field_dirty`, and the tail is `cx.call_super`.
    pub async fn _flush(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        todo!("TODO(port): models.py:31 uses mail.tools.discuss.StoreVersion.ensure_version / mark_field_as_written (mail tools unit)")
    }
}

method! {
    /// `with_user(self, user)` (models.py:37): override to ensure the guest
    /// context is removed as the target user in a with_user should never be
    /// considered as being the guest of the outside env.
    ///
    /// Deviation: the port registers no `with_user` in the base method chain
    /// (the BaseModel implementation is the inherent `Records::with_user`), so
    /// the override calls it directly instead of `cx.call_super`.
    pub async fn with_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let user: Value = p.get("user", Value::Null)?;
        p.done()?;
        // super().with_user(user): a user recordset crosses the call as ids;
        // Python takes `user.id` (or the falsy user keeps `self`)
        let uid = user
            .as_i64()
            .or_else(|| user.as_slice().and_then(|items| items.first()).and_then(Value::as_i64))
            .unwrap_or(0);
        let base = recs.with_user(uid);
        Ok(Ret::Records(base.with_context(vals! {"guest": null})))
    }
}

method! {
    /// `_additional_allowed_keys_properties_definition(self)` (models.py:42):
    /// allow `tracking` as a properties-definition key next to the base ones.
    pub async fn _additional_allowed_keys_properties_definition(
        recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let mut keys = match cx.call_super(recs, args, kwargs).await? {
            Ret::Value(value) => value.as_slice().map(<[Value]>::to_vec).unwrap_or_default(),
            Ret::None => Vec::new(),
            _ => {
                return Err(OdooError::internal(
                    "_additional_allowed_keys_properties_definition did not return a value",
                ))
            }
        };
        // super()._additional_allowed_keys_properties_definition() + ('tracking',)
        keys.push(v!("tracking"));
        Ok(Ret::Value(Value::from_vec(keys)))
    }
}

// ---------------------------------------------------------------------------
// CRUD
// ---------------------------------------------------------------------------

method! {
    /// `unlink(self)` (models.py:49): override unlink to delete records
    /// activities through (res_model, res_id).
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // record_ids = self.ids if (not self._abstract and not self._transient) else []
        let record_ids: Vec<Value> = if !recs.class().is_abstract() && !recs.class().is_transient() {
            recs.int_ids()?.into_iter().map(Value::Int).collect()
        } else {
            Vec::new()
        };
        let result = cx.call_super(recs, args, kwargs).await?;
        // during uninstallation of module mail, the search below will crash
        if !record_ids.is_empty() && !recs.env().registry().uninstalling_modules.contains("mail") {
            recs.model("mail.activity")
                .with_context(vals! {"active_test": false})
                .sudo(true)
                .search(
                    &v!([v!(["res_model", "=", recs.model_name()]), v!(["res_id", "in", Value::from_vec(record_ids)])]),
                    0,
                    None,
                    None,
                )
                .await?
                .unlink()
                .await?;
        }
        Ok(result)
    }
}

// ---------------------------------------------------------------------------
// CHECK ACCESS
// ---------------------------------------------------------------------------

method! {
    /// `_mail_get_operation_for_mail_message_operation(self,
    /// message_operation)` (models.py:64), `@api.model`: give document
    /// permission based on mail.message check permission. This is used when no
    /// other checks already granted permission (e.g. being notified, being
    /// author, ...).
    ///
    /// Return value is a list of tuples (domain, operation). The operation to
    /// apply on a record is the first operation where the record satisfies the
    /// domain.
    ///
    /// A list ``[(dom1, op1), (dom2, op2)]`` is means that the operation to
    /// check for a given document is equivalent to:
    ///
    /// ```text
    /// if record.sudo().filtered_domain(dom1):
    ///     return op1
    /// if record.sudo().filtered_domain(dom2):
    ///     return op2
    /// ```
    ///
    /// ```text
    /// for domain, operation in self._mail_get_operation_for_mail_message_operation(...):
    ///     if record.sudo().filtered_domain(domain):
    ///         record.check_access(operation)
    ///         break
    /// else:
    ///     # should not happen in real live as we tend to end with Domain.TRUE
    ///     raise AccessError  # no matching operation
    /// ```
    pub async fn _mail_get_operation_for_mail_message_operation(
        recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx,
    ) -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let message_operation: String = p.get("message_operation", String::new())?;
        p.done()?;
        let valid_operations = ["read", "write", "unlink", "create"];
        if !valid_operations.contains(&message_operation.as_str()) {
            return Err(OdooError::internal(
                "Invalid message operation, should be a valid ORM operation type",
            ));
        }
        // mail_post_access = getattr(self, '_mail_post_access', 'write')
        let mail_post_access = mail_class_attr(recs, "_mail_post_access", v!("write"))?;
        let mail_post_access = mail_post_access.to_string();
        if !valid_operations.contains(&mail_post_access.as_str()) {
            return Err(OdooError::internal(
                "Invalid _mail_post_access, should be a valid ORM operation type",
            ));
        }

        let check_access = if message_operation == "read" {
            "read"
        } else if message_operation == "create" {
            mail_post_access.as_str()
        } else {
            "write"
        };
        // return ((Domain.TRUE, check_access),) — Domain.TRUE is the empty
        // domain, the port keeps the list-of-pairs shape of the ported domains
        Ok(Ret::Value(v!([v!([v!([]), check_access])])))
    }
}

// ---------------------------------------------------------------------------
// FIELDS HELPERS
// ---------------------------------------------------------------------------

/// `_mail_get_companies(self, default=False)` (models.py:141): the record
/// companies, as the `(record id, company ids)` pairs in record order (the
/// registered method carries them as an object keyed by record id).
pub(crate) async fn mail_get_companies_impl(
    recs: &Records,
    default_company_ids: &[i64],
) -> OdooResult<Vec<(i64, Vec<i64>)>> {
    // default_company = default or self.env['res.company']
    let default_company = if default_company_ids.is_empty() {
        recs.model("res.company")
    } else {
        recs.model("res.company").browse(default_company_ids.iter().copied().map(Id::Db).collect::<Vec<_>>())
    };
    // company_fname = self._mail_get_company_field()
    let company_fname = mail_get_company_field_impl(recs)?;
    let ids_of = |company: &Records| -> Vec<i64> { company.ids().iter().filter_map(Id::as_i64).collect() };
    let mut result = Vec::with_capacity(recs.len());
    for record in recs.iter() {
        let company_ids: Vec<i64> = match &company_fname {
            Some(fname) => {
                let company = record.recs(fname).await?;
                if company.is_empty() {
                    ids_of(&default_company)
                } else {
                    ids_of(&company)
                }
            }
            None => ids_of(&default_company),
        };
        let res_id = record.id()?.as_i64().ok_or_else(|| {
            OdooError::internal("_mail_get_companies: the record has no database id yet")
        })?;
        result.push((res_id, company_ids));
    }
    Ok(result)
}

/// `_mail_get_company_field(self)` (models.py:137): `'company_id' if
/// 'company_id' in self else False`.
pub(crate) fn mail_get_company_field_impl(recs: &Records) -> OdooResult<Option<String>> {
    if recs.contains_field("company_id") {
        Ok(Some("company_id".to_string()))
    } else {
        Ok(None)
    }
}

method! {
    /// `_mail_get_alias_domains(self, default_company=False)` (models.py:111):
    /// return alias domain linked to each record in self. It is based on the
    /// company (record's company, environment company) and fallback on the
    /// first found alias domain if configuration is not correct.
    ///
    /// :param <res.company> default_company: default company in case records
    ///   have no company (or no company field); defaults to env.company;
    ///
    /// :return: for each record ID in self, found <mail.alias.domain> (the
    ///   recordsets travel as ids, keyed by record id)
    pub async fn _mail_get_alias_domains(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_company_ids: Vec<i64> = p.get("default_company", Vec::new())?;
        p.done()?;

        // default_company or self.env.company
        let default_ids: Vec<i64> = if default_company_ids.is_empty() {
            recs.env().company().await?.int_ids()?
        } else {
            default_company_ids
        };
        let companies_value = ret_value(
            recs.call("_mail_get_companies", &[Value::from_vec(default_ids.iter().map(|id| Value::Int(*id)).collect::<Vec<_>>())], &Object::new())
                .await?,
            "Base._mail_get_companies",
        )?;

        // prepare default alias domain, fetch only if necessary
        // default_domain = (default_company or self.env.company).alias_domain_id
        let alias_ids_of = |company: &Records| -> Vec<i64> {
            company.ids().iter().filter_map(Id::as_i64).collect()
        };
        let mut default_domain: Vec<i64> = alias_ids_of(
            &recs
                .model("res.company")
                .browse(default_ids.iter().copied().map(Id::Db).collect::<Vec<_>>())
                .recs("alias_domain_id")
                .await?,
        );
        // all_companies = self.env['res.company'].browse({comp.id for comp in record_companies.values()})
        let mut all_company_ids: Vec<i64> = Vec::new();
        for company_ids in companies_value.as_object().map(|o| o.values()).into_iter().flatten() {
            for id in company_ids.as_slice().unwrap_or(&[]).iter().filter_map(Value::as_i64) {
                if !all_company_ids.contains(&id) {
                    all_company_ids.push(id);
                }
            }
        }
        // early optimization: search only if necessary
        if default_domain.is_empty() {
            let all_companies = recs
                .model("res.company")
                .browse(all_company_ids.iter().copied().map(Id::Db).collect::<Vec<_>>());
            let mut some_missing = false;
            for company in all_companies.iter() {
                if company.recs("alias_domain_id").await?.is_empty() {
                    some_missing = true;
                    break;
                }
            }
            if some_missing {
                default_domain =
                    alias_ids_of(&recs.model("mail.alias.domain").search(&v!([]), 0, Some(1), None).await?);
            }
        }

        // return {record.id: record_companies[record.id].alias_domain_id or default_domain}
        let companies = companies_value
            .as_object()
            .cloned()
            .ok_or_else(|| OdooError::internal("_mail_get_companies did not return an object"))?;
        let mut alias_domains = Object::new();
        for record in recs.iter() {
            let res_id = record.id()?.as_i64().unwrap_or(0);
            let company_ids = companies
                .get(&res_id.to_string())
                .and_then(Value::as_slice)
                .map(|ids| ids.iter().filter_map(Value::as_i64).collect::<Vec<_>>())
                .unwrap_or_default();
            let record_domain = alias_ids_of(
                &recs
                    .model("res.company")
                    .browse(company_ids.iter().copied().map(Id::Db).collect::<Vec<_>>())
                    .recs("alias_domain_id")
                    .await?,
            );
            let domain_ids = if record_domain.is_empty() { default_domain.clone() } else { record_domain };
            alias_domains.insert(value_key_of_id(record.id()?)?, Value::from_vec(domain_ids));
        }
        Ok(Ret::Value(Value::Object(alias_domains)))
    }
}

/// The `Object` key of a record id (a database id as a string; a new id is an
/// internal error, like using it as a Python dict key before saving).
pub(crate) fn value_key_of_id(id: Id) -> OdooResult<String> {
    match id {
        Id::Db(id) => Ok(id.to_string()),
        Id::New(new_id) => Err(OdooError::internal(format!(
            "cannot key a result by the unsaved record id {new_id:?}"
        ))),
    }
}

method! {
    /// `_mail_get_company_field(self)` (models.py:137), `@api.model`:
    /// `'company_id' if 'company_id' in self else False`.
    pub async fn _mail_get_company_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(match mail_get_company_field_impl(recs)? {
            Some(fname) => Value::from(fname),
            None => Value::Bool(false),
        }))
    }
}

method! {
    /// `_mail_get_companies(self, default=False)` (models.py:141): return
    /// company linked to each record in self.
    ///
    /// :param <res.company> default: default value if no company field is
    ///   found or if it holds a void value. Defaults to a void recordset;
    ///
    /// :return: for each record ID in self, found <res.company> (the
    ///   recordsets travel as ids, keyed by record id)
    pub async fn _mail_get_companies(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default_company_ids: Vec<i64> = p.get("default", Vec::new())?;
        p.done()?;
        let companies = mail_get_companies_impl(recs, &default_company_ids).await?;
        let mut result = Object::new();
        for (res_id, company_ids) in companies {
            result.insert(res_id.to_string(), Value::from_vec(company_ids));
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `_mail_get_customer(self, introspect_fields=False)` (models.py:156):
    /// return the 'main partner' (customer business wise) of the record.
    /// Mainly a helper for future changes e.g. main customer in templates.
    pub async fn _mail_get_customer(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let introspect_fields: bool = p.get("introspect_fields", false)?;
        p.done()?;
        recs.ensure_one()?;
        // customers = self._mail_get_partners(introspect_fields=introspect_fields)[self.id]
        let partners_value = ret_value(
            recs.call(
                "_mail_get_partners",
                &[],
                &vals! {"introspect_fields": introspect_fields},
            )
            .await?,
            "Base._mail_get_partners",
        )?;
        let res_id = recs.id()?.as_i64().unwrap_or(0);
        let customer_ids: Vec<i64> = partners_value
            .as_object()
            .and_then(|partners| partners.get(&res_id.to_string()))
            .and_then(Value::as_slice)
            .map(|ids| ids.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default();
        // return customers[0] if customers else self.env['res.partner']
        if customer_ids.is_empty() {
            return Ok(Ret::Records(recs.model("res.partner")));
        }
        Ok(Ret::Records(
            recs.model("res.partner")
                .browse(customer_ids.iter().copied().map(Id::Db).collect::<Vec<_>>()),
        ))
    }
}

/// `_mail_get_partner_fields(self, introspect_fields=False)` (models.py:163):
/// the fields to use to find the contact to link when sending emails or
/// notifications. Having partner is not always necessary but gives more
/// flexibility to notifications management.
///
/// :param bool introspect_fields: if no field is found by default heuristics,
///   introspect model to find relational fields towards res.partner model.
///   This is used notably when partners are mandatory like in voip;
///
/// :return: list of valid field names that can be used to retrieve a partner
///   (customer) on the record;
pub(crate) fn mail_get_partner_fields_impl(recs: &Records, introspect_fields: bool) -> Vec<String> {
    let mut partner_fnames: Vec<String> = ["partner_id", "partner_ids"]
        .iter()
        .filter(|fname| recs.contains_field(fname))
        .map(|fname| fname.to_string())
        .collect();
    if partner_fnames.is_empty() && introspect_fields {
        for (fname, fvalue) in recs.class().fields.iter() {
            if fvalue.ty == FieldType::Many2one && fvalue.comodel() == Some("res.partner") {
                partner_fnames.push(fname.clone());
            }
        }
    }
    partner_fnames
}

method! {
    /// The registered form of [`mail_get_partner_fields_impl`] (models.py:163),
    /// `@api.model`.
    pub async fn _mail_get_partner_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let introspect_fields: bool = p.get("introspect_fields", false)?;
        p.done()?;
        let fnames: Vec<Value> =
            mail_get_partner_fields_impl(recs, introspect_fields).into_iter().map(Value::from).collect();
        Ok(Ret::Value(Value::from_vec(fnames)))
    }
}

method! {
    /// `mail_get_partner_fields(self)` (models.py:185).
    pub async fn mail_get_partner_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let ret = recs.call("_mail_get_partner_fields", &[], &Object::new()).await?;
        Ok(Ret::Value(ret_value(ret, "Base._mail_get_partner_fields")?))
    }
}

method! {
    /// `_mail_get_partners(self, introspect_fields=False)` (models.py:188):
    /// give the default partners (customers) associated to customers.
    ///
    /// :param bool introspect_fields: see '_mail_get_partner_fields';
    ///
    /// :return: for each record ID, a res.partner recordsets being default
    ///   customers to contact (the recordsets travel as ids, keyed by record
    ///   id);
    pub async fn _mail_get_partners(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let introspect_fields: bool = p.get("introspect_fields", false)?;
        p.done()?;
        let partners_value = ret_value(
            recs.call("_mail_get_partner_fields", &[], &vals! {"introspect_fields": introspect_fields})
                .await?,
            "Base._mail_get_partner_fields",
        )?;
        let partner_fields: Vec<String> = partners_value
            .as_slice()
            .map(|fnames| fnames.iter().filter_map(Value::as_str).map(str::to_string).collect())
            .unwrap_or_default();
        // all_pids = {pid for record in self for fn in partner_fields for pid in record[fn].ids}
        let mut all_pids: Vec<i64> = Vec::new();
        let mut records_partners = Object::new();
        for record in recs.iter() {
            // pids = tools.unique(pid for fn in partner_fields for pid in record[fn].ids)
            let mut pids: Vec<i64> = Vec::new();
            for fname in &partner_fields {
                if let Ok(partners) = record.recs(fname).await {
                    for id in partners.ids() {
                        if let Some(pid) = id.as_i64() {
                            if !pids.contains(&pid) {
                                pids.push(pid);
                            }
                            if !all_pids.contains(&pid) {
                                all_pids.push(pid);
                            }
                        }
                    }
                }
            }
            // self.env['res.partner'].browse(pids).with_prefetch(all_pids) — the
            // port keeps no separate prefetch sequence (see the status file)
            let _ = &all_pids;
            records_partners.insert(value_key_of_id(record.id()?)?, Value::from_vec(pids));
        }
        Ok(Ret::Value(Value::Object(records_partners)))
    }
}

/// `_mail_get_primary_email_field(self)` (models.py:204): check if the
/// "_primary_email" model attribute is correctly set and matches an existing
/// field, and return it. Otherwise return None.
pub(crate) fn mail_get_primary_email_field_impl(recs: &Records) -> OdooResult<Option<String>> {
    let primary_email = mail_class_attr(recs, "_primary_email", Value::Null)?;
    let primary_email = primary_email.as_str().unwrap_or_default().to_string();
    if !primary_email.is_empty() && recs.contains_field(&primary_email) {
        return Ok(Some(primary_email));
    }
    Ok(None)
}

method! {
    /// The registered form of [`mail_get_primary_email_field_impl`]
    /// (models.py:204), `@api.model`.
    pub async fn _mail_get_primary_email_field(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(match mail_get_primary_email_field_impl(recs)? {
            Some(fname) => Value::from(fname),
            None => Value::Null,
        }))
    }
}

method! {
    /// `_mail_get_primary_email(self)` (models.py:213): based on
    /// "_primary_email", fetch primary email. Helper to override when there is
    /// no easy field access.
    pub async fn _mail_get_primary_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // fname = primary_email if primary_email and primary_email in self._fields else None
        let fname = mail_get_primary_email_field_impl(recs)?;
        let mut result = Object::new();
        for record in recs.iter() {
            // record[fname] if fname else False
            let value = match &fname {
                Some(fname) => record.get(fname).await?,
                None => Value::Bool(false),
            };
            result.insert(value_key_of_id(record.id()?)?, value);
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `mail_allowed_qweb_expressions(self)` (models.py:222), `@api.model`:
    /// QWeb expressions allowed if we are not template editor.
    pub async fn mail_allowed_qweb_expressions(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let _ = recs;
        Ok(Ret::Value(v!([
            "object.name",
            "object.contact_name",
            "object.partner_id",
            "object.partner_id.name",
            "object.user_id",
            "object.user_id.name",
            "object.user_id.signature",
        ])))
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_meta_extends_base_abstract() {
        let def = Base;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        // `_inherit = 'base'`, no `_name`
        assert_eq!(meta.name, None);
        assert_eq!(meta.inherit, vec!["base".to_string()]);
        // models.AbstractModel
        assert!(meta.abstract_);
        assert!(!meta.auto);
        // the class declares no field
        assert!(def.fields().is_empty());
    }

    #[test]
    fn test_class_attribute_mail_defaults_to_email() {
        // `_mail_defaults_to_email = False` (models.py:24)
        assert!(!Base::MAIL_DEFAULTS_TO_EMAIL);
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = Base.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_flush",
                "with_user",
                "_additional_allowed_keys_properties_definition",
                "unlink",
                "_mail_get_operation_for_mail_message_operation",
                "_mail_get_alias_domains",
                "_mail_get_company_field",
                "_mail_get_companies",
                "_mail_get_customer",
                "_mail_get_partner_fields",
                "mail_get_partner_fields",
                "_mail_get_partners",
                "_mail_get_primary_email_field",
                "_mail_get_primary_email",
                "mail_allowed_qweb_expressions",
                "_message_add_default_recipients",
                "_message_get_default_recipients",
                "_message_add_suggested_recipients",
                "_message_get_suggested_recipients_batch",
                "_sort_suggested_messages",
                "_message_get_suggested_recipients",
                "_notify_get_reply_to",
                "_notify_get_reply_to_batch",
                "_notify_get_reply_to_formatted_email",
                "_alias_get_error",
                "_get_default_activity_view",
                "_mail_get_message_subtypes",
                "_store_model_name_fields",
                "_notify_by_email_get_headers",
                "_get_html_link",
                "_get_html_link_with_href",
                "_get_backend_root_menu_ids",
                "_find_value_from_field_path",
                "_mail_get_timezone",
            ]
        );
        let flags_of = |name: &str| {
            methods.iter().find(|m| m.name == name).map(|m| m.flags.clone()).unwrap()
        };
        // @api.model
        assert!(flags_of("_mail_get_operation_for_mail_message_operation").model);
        assert!(flags_of("_mail_get_company_field").model);
        assert!(flags_of("_mail_get_partner_fields").model);
        assert!(flags_of("_mail_get_primary_email_field").model);
        assert!(flags_of("mail_allowed_qweb_expressions").model);
        assert!(flags_of("_message_get_suggested_recipients_batch").model);
        assert!(flags_of("_get_default_activity_view").model);
        assert!(flags_of("_get_backend_root_menu_ids").model);
        // no decorator on the others
        assert!(!flags_of("_flush").model);
        assert!(!flags_of("with_user").model);
        assert!(!flags_of("unlink").model);
        assert!(!flags_of("_mail_get_alias_domains").model);
    }
}
