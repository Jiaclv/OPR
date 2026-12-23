//! Port of `odoo/addons/mail/models/mail_alias_mixin_optional.py` (unit
//! mail-mdl-mail_alias_domain): `MailAliasMixinOptional`
//! (`mail.alias.mixin.optional`).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::addon::ModelDef;
use odoo_orm::domains::Domain;
use odoo_orm::fields::{FieldDef, IndexSpec};
use odoo_orm::method;
use odoo_orm::method::{Method, Params, Ret};
use odoo_orm::model_class::ModelMeta;
use odoo_orm::prelude::*;

use super::{call_value, db_id, id_or_false, rec_ids_value, ret_records, ret_value};

/// `ALIAS_WRITEABLE_FIELDS` (mail_alias_mixin_optional.py:19): the fields of
/// `mail.alias` the mixin is allowed to write.
pub(crate) const ALIAS_WRITEABLE_FIELDS: [&str; 5] =
    ["alias_domain_id", "alias_name", "alias_contact", "alias_defaults", "alias_bounced_content"];

/// `class MailAliasMixinOptional(models.AbstractModel)`
/// (mail_alias_mixin_optional.py:11): a mixin for models that handles
/// underlying 'mail.alias' records to use the mail gateway. Field is not
/// mandatory and its creation is done dynamically based on given
/// 'alias_name', allowing to gradually populate the alias table without
/// having void aliases as when used with an inherits-like implementation.
pub struct MailAliasMixinOptional;

impl ModelDef for MailAliasMixinOptional {
    fn module(&self) -> &'static str {
        "mail"
    }

    fn meta(&self) -> ModelMeta {
        ModelMeta::new("mail.alias.mixin.optional") // _name
            .description("Email Aliases Mixin (light)") // _description
            .abstract_() // models.AbstractModel
    }

    fn fields(&self) -> Vec<FieldDef> {
        vec![
            FieldDef::many2one("alias_id", "mail.alias")
                .string("Alias")
                .ondelete("restrict")
                .required(false)
                .copy(false)
                .index(IndexSpec::BTreeNotNull),
            FieldDef::char("alias_name").related("alias_id.alias_name").readonly(false),
            FieldDef::many2one("alias_domain_id", "mail.alias.domain")
                .string("Alias Domain")
                .related("alias_id.alias_domain_id")
                .readonly(false),
            FieldDef::char("alias_domain").string("Alias Domain Name").related("alias_id.alias_domain"),
            FieldDef::text("alias_defaults").related("alias_id.alias_defaults"),
            FieldDef::char("alias_email")
                .string("Email Alias")
                .compute("_compute_alias_email")
                .search("_search_alias_email"),
        ]
    }

    fn methods(&self) -> Vec<Method> {
        vec![
            // @api.depends('alias_domain', 'alias_name')
            Method::new("_compute_alias_email", _compute_alias_email).depends(&["alias_domain", "alias_name"]),
            Method::new("_search_alias_email", _search_alias_email),
            // @api.model_create_multi
            Method::new("create", create).create_multi(),
            Method::new("write", write),
            Method::new("unlink", unlink),
            Method::new("copy_data", copy_data),
            // @api.model
            Method::new("_require_new_alias", _require_new_alias).model(),
            Method::new("_alias_get_alias_domain_id", _alias_get_alias_domain_id),
            Method::new("_alias_get_creation_values", _alias_get_creation_values),
            // @api.model
            Method::new("_alias_filter_fields", _alias_filter_fields).model(),
        ]
    }
}

method! {
    /// `_compute_alias_email(self)` (mail_alias_mixin_optional.py:31),
    /// `@api.depends('alias_domain', 'alias_name')`: alias email can be used
    /// in views, as it is Falsy when having no domain or no name. Alias
    /// display name itself contains more info and cannot be used as it is in
    /// views.
    pub async fn _compute_alias_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for record in recs.iter() {
            record.set("alias_email", Value::Bool(false)).await?;
        }
        for record in recs
            .filtered(|rec| {
                Box::pin(async move {
                    Ok(rec.get("alias_name").await?.is_truthy() && rec.get("alias_domain").await?.is_truthy())
                })
            })
            .await?
            .iter()
        {
            // Python: `record.alias_email = f"{record.alias_name}@{record.alias_domain}"`
            let alias_name = record.get("alias_name").await?.to_string();
            let alias_domain = record.get("alias_domain").await?.to_string();
            record.set("alias_email", format!("{alias_name}@{alias_domain}")).await?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_search_alias_email(self, operator, operand)`
    /// (mail_alias_mixin_optional.py:39): the `search` method of
    /// `alias_email`.
    pub async fn _search_alias_email(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let operator: String = p.get("operator", String::new())?;
        let operand: Value = p.get("operand", Value::Null)?;
        p.done()?;
        // Python: `if operator in Domain.NEGATIVE_OPERATORS: return NotImplemented`
        // — a negative operator is not supported through the related field;
        // Python raises a `TypeError` on the `NotImplemented` result.
        if odoo_orm::domains::NEGATIVE_CONDITION_OPERATORS.contains_key(operator.as_str()) {
            return Err(OdooError::internal(format!(
                "TypeError: unsupported operand for _search_alias_email: {operator:?}"
            )));
        }
        let mut domain = Domain::condition("alias_id.alias_full_name", operator.as_str(), operand.clone());
        // Python: `if operator == 'in' and False in operand: domain |= Domain('alias_id', '=', False)`
        // (relation may be falsy)
        if operator == "in" {
            let has_false = match operand.as_slice() {
                Some(items) => items.iter().any(|item| !item.is_truthy()),
                None => false,
            };
            if has_false {
                domain = domain.or_(Domain::condition("alias_id", "=", Value::Bool(false)));
            }
        }
        // the domain travels as its legacy leaves (the caller parses them back)
        Ok(Ret::Value(Value::from_vec(domain.iter_legacy())))
    }
}

method! {
    /// `create(self, vals_list)` (mail_alias_mixin_optional.py:52),
    /// `@api.model_create_multi`: create aliases using sudo if an alias is
    /// required, notably if its name is given.
    pub async fn create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_value: Value = p.get("vals_list", Value::Null)?;
        p.done()?;
        let mut vals_list = super::vals_list_value(&vals_list_value)?;

        // prefetch company information, used for alias domain
        // Python: `company_fname = self._mail_get_company_field()`
        let company_fname_value = call_value(recs, "_mail_get_company_field", &[], &Object::new()).await?;
        let company_fname = company_fname_value.as_str().map(String::from);
        let company_id_default;
        let company_prefetch_ids: Vec<i64>;
        match &company_fname {
            Some(fname) => {
                // Python: `company_id_default = self.default_get([company_fname]).get(company_fname)
                //          or self.env.company.id`
                let defaults = ret_value(recs.call("default_get", &[v!([fname.as_str()])], &Object::new()).await?, "default_get")?;
                let default_value =
                    defaults.as_object().and_then(|d| d.get(fname)).cloned().unwrap_or(Value::Bool(false));
                let default_id = if default_value.is_truthy() {
                    default_value.to_i64().ok_or_else(|| {
                        OdooError::internal(format!("default_get({fname}) is not a company id"))
                    })?
                } else {
                    let env_company = recs.env().company().await?;
                    db_id(&env_company.id()?)?
                };
                // Python: `company_prefetch_ids = {vals[company_fname] for vals in vals_list
                //          if vals.get(company_fname)}` + `add(company_id_default)`
                let mut ids: Vec<i64> = Vec::new();
                for vals in &vals_list {
                    if let Some(value) = vals.get(fname) {
                        if value.is_truthy() {
                            if let Some(id) = value.to_i64() {
                                ids.push(id);
                            }
                        }
                    }
                }
                ids.push(default_id);
                company_prefetch_ids = ids;
                company_id_default = default_id;
            }
            None => {
                // Python: `company_id_default = self.env.company.id`
                let company = recs.env().company().await?;
                let id = db_id(&company.id()?)?;
                company_prefetch_ids = vec![id];
                company_id_default = id;
            }
        }
        // a set in Python: dedupe, keep the first occurrences
        let mut seen: HashSet<i64> = HashSet::new();
        let company_prefetch_ids: Vec<i64> = {
            let mut prefetch = company_prefetch_ids;
            prefetch.retain(|id| seen.insert(*id));
            prefetch
        };

        // prepare all alias values
        let mut alias_vals_list: Vec<Object> = Vec::new();
        let mut record_vals_list: Vec<Object> = Vec::new();
        for vals in vals_list.iter_mut() {
            if vals.get("alias_name").is_some_and(Value::is_truthy) {
                // Python: `vals['alias_name'] = self.env['mail.alias']._sanitize_alias_name(vals['alias_name'])`
                let alias_name = vals.get("alias_name").cloned().unwrap_or(Value::Bool(false));
                let sanitized = call_value(
                    &recs.model("mail.alias"),
                    "_sanitize_alias_name",
                    &[alias_name],
                    &Object::new(),
                )
                .await?;
                vals.insert("alias_name".to_string(), sanitized);
            }
            if require_new_alias(recs, &Value::Object(vals.clone())).await? {
                // Python: `company_id = vals.get(company_fname) or company_id_default`
                let company_id = match &company_fname {
                    Some(fname) => match vals.get(fname) {
                        Some(value) if value.is_truthy() => value
                            .to_i64()
                            .ok_or_else(|| OdooError::internal(format!("{fname} is not a company id")))?,
                        _ => company_id_default,
                    },
                    None => company_id_default,
                };
                // Python: `company = self.env['res.company'].with_prefetch(company_prefetch_ids).browse(company_id)`
                let company = recs
                    .model("res.company")
                    .with_prefetch(Some(&ids_of_prefetch(&company_prefetch_ids)))
                    .browse(company_id);
                // Python: `alias_vals, record_vals = self._alias_filter_fields(vals)`
                let filtered = call_value(recs, "_alias_filter_fields", &[Value::Object(vals.clone())], &Object::new()).await?;
                let (alias_vals_value, record_vals_value) = filtered
                    .as_slice()
                    .and_then(|items| match items {
                        [alias_vals, record_vals] => Some((alias_vals.clone(), record_vals.clone())),
                        _ => None,
                    })
                    .ok_or_else(|| OdooError::internal("_alias_filter_fields did not return a pair of dicts"))?;
                let mut alias_vals = Object::from_value(&alias_vals_value)?;
                // generate record-agnostic base alias values
                // Python: `alias_vals.update(self.env[self._name].with_context(
                //              default_alias_domain_id=alias_vals.get('alias_domain_id', company.alias_domain_id.id)
                //          )._alias_get_creation_values())`
                let default_domain_id = match alias_vals.get("alias_domain_id") {
                    Some(value) => value.clone(),
                    None => id_or_false(&company.recs("alias_domain_id").await?)?,
                };
                let creation_values = call_value(
                    &recs.model(recs.model_name()).with_context(vals! {"default_alias_domain_id": default_domain_id}),
                    "_alias_get_creation_values",
                    &[],
                    &Object::new(),
                )
                .await?;
                let creation_values = Object::from_value(&creation_values)?;
                for (key, value) in creation_values {
                    alias_vals.insert(key, value);
                }
                alias_vals_list.push(alias_vals);
                record_vals_list.push(Object::from_value(&record_vals_value)?);
            }
        }

        // create all aliases
        // Python: `alias_ids = iter(self.env['mail.alias'].sudo().create(alias_vals_list).ids)`
        let mut alias_ids: Vec<i64> = Vec::new();
        if !alias_vals_list.is_empty() {
            let aliases = ret_records(
                recs.model("mail.alias").sudo(true).call("create", &[Value::from_vec(alias_vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>())], &Object::new()).await?,
                &recs.model("mail.alias"),
                "mail.alias.create",
            )?;
            alias_ids = aliases.int_ids()?;
        }
        let mut alias_ids_iter = alias_ids.into_iter();

        // update alias values in create vals directly
        let mut valid_vals_list: Vec<Object> = Vec::new();
        let mut record_vals_iter = record_vals_list.into_iter();
        for vals in vals_list.into_iter() {
            if require_new_alias(recs, &Value::Object(vals.clone())).await? {
                let mut record_vals = record_vals_iter
                    .next()
                    .ok_or_else(|| OdooError::internal("create: ran out of record values"))?;
                let alias_id = alias_ids_iter
                    .next()
                    .ok_or_else(|| OdooError::internal("create: ran out of alias ids"))?;
                record_vals.insert("alias_id".to_string(), Value::Int(alias_id));
                valid_vals_list.push(record_vals);
            } else {
                valid_vals_list.push(vals);
            }
        }

        // Python: `records = super().create(valid_vals_list)`
        let super_args = [Value::from_vec(
            valid_vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>(),
        )];
        let records = ret_records(cx.call_super(recs, &super_args, &Object::new()).await?, recs, "super().create")?;

        // update alias values with values coming from record, post-create to
        // have access to all its values (notably its ID)
        let records_walias = records.filtered_field("alias_id").await?;
        for record in records_walias.iter() {
            let alias_values = call_value(&record, "_alias_get_creation_values", &[], &Object::new()).await?;
            record.recs("alias_id").await?.sudo(true).write(Object::from_value(&alias_values)?).await?;
        }

        Ok(Ret::Records(records))
    }
}

method! {
    /// `write(self, vals)` (mail_alias_mixin_optional.py:108): split writable
    /// fields of mail.alias and other fields alias fields will write with
    /// sudo and the other normally. Also handle alias_domain_id update. If
    /// alias does not exist and we try to set a name, create the alias
    /// automatically.
    pub async fn write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_value: Value = p.get("vals", Value::Null)?;
        p.done()?;
        let vals = Object::from_value(&vals_value)?;

        // create missing aliases
        if vals.get("alias_name").is_some_and(Value::is_truthy) {
            // Python: `alias_create_values = [dict(record._alias_get_creation_values(),
            //              alias_name=self.env['mail.alias']._sanitize_alias_name(vals['alias_name']))
            //          for record in self.filtered(lambda rec: not rec.alias_id)]`
            let no_alias = recs
                .filtered(|rec| Box::pin(async move { Ok(rec.recs("alias_id").await?.is_empty()) }))
                .await?;
            let sanitized_name = call_value(
                &recs.model("mail.alias"),
                "_sanitize_alias_name",
                &[vals.get("alias_name").cloned().unwrap_or(Value::Bool(false))],
                &Object::new(),
            )
            .await?;
            let mut alias_create_values: Vec<Object> = Vec::new();
            for record in no_alias.iter() {
                let mut values =
                    Object::from_value(&call_value(&record, "_alias_get_creation_values", &[], &Object::new()).await?)?;
                values.insert("alias_name".to_string(), sanitized_name.clone());
                alias_create_values.push(values);
            }
            if !alias_create_values.is_empty() {
                // Python: `aliases = self.env['mail.alias'].sudo().create(alias_create_values)`
                let aliases = ret_records(
                    recs.model("mail.alias").sudo(true).call("create", &[Value::from_vec(alias_create_values.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>())], &Object::new()).await?,
                    &recs.model("mail.alias"),
                    "mail.alias.create",
                )?;
                // Python: `for record, alias in zip(self.filtered(lambda rec: not rec.alias_id), aliases):`
                let alias_ids = aliases.int_ids()?;
                for (record, alias_id) in no_alias.iter().zip(alias_ids) {
                    record.set("alias_id", Value::Int(alias_id)).await?;
                }
            }
        }

        // Python: `alias_vals, record_vals = self._alias_filter_fields(vals, filters=self.ALIAS_WRITEABLE_FIELDS)`
        let filter_kwargs = vals! {"filters": Value::from_vec(ALIAS_WRITEABLE_FIELDS.iter().map(|f| Value::from(*f)))};
        let filtered = call_value(recs, "_alias_filter_fields", &[Value::Object(vals.clone())], &filter_kwargs).await?;
        let (alias_vals_value, record_vals_value) = filtered
            .as_slice()
            .and_then(|items| match items {
                [alias_vals, record_vals] => Some((alias_vals.clone(), record_vals.clone())),
                _ => None,
            })
            .ok_or_else(|| OdooError::internal("_alias_filter_fields did not return a pair of dicts"))?;
        let alias_vals = Object::from_value(&alias_vals_value)?;
        let record_vals = Object::from_value(&record_vals_value)?;
        if !record_vals.is_empty() {
            cx.call_super(recs, &[Value::Object(record_vals.clone())], &Object::new()).await?;
        }

        // synchronize alias domain if company environment changed
        let company_fname_value = call_value(recs, "_mail_get_company_field", &[], &Object::new()).await?;
        if let Some(company_fname) = company_fname_value.as_str() {
            if vals.contains_key(company_fname) {
                // Python: `alias_domain_values = self.filtered('alias_id')._alias_get_alias_domain_id()`
                let alias_domain_values = alias_get_alias_domain_id_impl(&recs.filtered_field("alias_id").await?).await?;
                for (record, alias_domain_id) in alias_domain_values {
                    record.sudo(true).set("alias_domain_id", id_or_false(&alias_domain_id)?).await?;
                }
            }
        }

        // Python: `if alias_vals and (record_vals or self.browse().has_access('write')):`
        if !alias_vals.is_empty()
            && (!record_vals.is_empty() || recs.browse(()).has_access("write").await?)
        {
            recs.mapped_recs("alias_id").await?.sudo(true).write(alias_vals).await?;
        }

        Ok(Ret::Value(v!(true)))
    }
}

method! {
    /// `unlink(self)` (mail_alias_mixin_optional.py:143): delete the given
    /// records, and cascade-delete their corresponding alias.
    pub async fn unlink(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let aliases = recs.mapped_recs("alias_id").await?;
        let res = cx.call_super(recs, args, kwargs).await?;
        aliases.sudo(true).unlink().await?;
        Ok(res)
    }
}

method! {
    /// `copy_data(self, default=None)` (mail_alias_mixin_optional.py:150):
    /// drop the alias fields the caller must not copy (everything of
    /// `mail.alias` but [`ALIAS_WRITEABLE_FIELDS`]).
    pub async fn copy_data(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let default: Option<Object> = p.opt("default")?;
        p.done()?;
        let default_kwarg = default.map(Value::Object).unwrap_or(Value::Null);
        let vals_list_value = ret_value(
            cx.call_super(recs, &[], &vals! {"default": default_kwarg}).await?,
            "super().copy_data",
        )?;
        // Python: `not_writable_fields = set(self.env['mail.alias']._fields.keys())
        //          - set(self.ALIAS_WRITEABLE_FIELDS)`
        let alias_fields = recs.model("mail.alias").class().fields.keys().cloned().collect::<HashSet<String>>();
        let mut not_writable_fields = alias_fields;
        for field in ALIAS_WRITEABLE_FIELDS {
            not_writable_fields.remove(field);
        }
        let mut vals_list = Vec::<Value>::from_value(&vals_list_value)?;
        for vals in vals_list.iter_mut() {
            if let Some(object) = vals.as_object_mut() {
                for field in &not_writable_fields {
                    object.shift_remove(field);
                }
            }
        }
        Ok(Ret::Value(Value::from_vec(vals_list)))
    }
}

method! {
    /// `_require_new_alias(self, record_vals)` (mail_alias_mixin_optional.py:160),
    /// `@api.model`: create only if no existing alias, and if a name is
    /// given, to avoid creating inactive aliases (falsy name).
    pub async fn _require_new_alias(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let record_vals: Value = p.get("record_vals", Value::Null)?;
        p.done()?;
        Ok(Ret::Value(Value::from(require_new_alias(recs, &record_vals).await?)))
    }
}

/// The body of `_require_new_alias` (a plain `bool` result for the local
/// callers).
async fn require_new_alias(recs: &Records, record_vals: &Value) -> OdooResult<bool> {
    let _ = recs;
    // Python: `return not record_vals.get('alias_id') and record_vals.get('alias_name')`
    let has_alias_id = record_vals.get("alias_id").is_some_and(Value::is_truthy);
    let has_alias_name = record_vals.get("alias_name").is_some_and(Value::is_truthy);
    Ok(!has_alias_id && has_alias_name)
}

method! {
    /// `_alias_get_alias_domain_id(self)` (mail_alias_mixin_optional.py:169):
    /// return alias domain value to synchronize with owner's company.
    /// Implementing it with a compute is complicated, as its
    /// 'alias_domain_id' is a field on 'mail.alias' model, coming from
    /// 'alias_id' field and due to current implementation of the mixin,
    /// notably the create / write overrides, compute is not called in all
    /// cases. We therefore use a tool method to call in the mixin.
    ///
    /// The record keys of the Python dict travel as a list of
    /// `{'record': ids, 'alias_domain_id': ids}` (contract §13).
    pub async fn _alias_get_alias_domain_id(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let values = alias_get_alias_domain_id_impl(recs).await?;
        let items: Vec<Value> = values
            .into_iter()
            .map(|(record, alias_domain_id)| -> OdooResult<Value> {
                Ok(vals! {
                    "record": rec_ids_value(&record)?,
                    "alias_domain_id": rec_ids_value(&alias_domain_id)?,
                }
                .into())
            })
            .collect::<OdooResult<Vec<_>>>()?;
        Ok(Ret::Value(Value::from_vec(items)))
    }
}

/// The body of `_alias_get_alias_domain_id`: the (record, alias domain)
/// pairs of the Python dict.
pub(crate) async fn alias_get_alias_domain_id_impl(recs: &Records) -> OdooResult<Vec<(Records, Records)>> {
    // Python: `record_companies = self._mail_get_companies()`
    let record_companies = super::record_companies(recs).await?;
    let mut alias_domain_values: Vec<(Records, Records)> = Vec::with_capacity(recs.len());
    for record in recs.iter() {
        // Python: `record_company = record_companies[record.id]`
        let record_id = db_id(&record.id()?)?;
        let record_company = &record_companies
            .iter()
            .find(|(id, _)| *id == record_id)
            .map(|(_, company)| company)
            .ok_or_else(|| OdooError::internal(format!("_mail_get_companies has no company for {record_id}")))?;
        // Python: `record_company.alias_domain_id or record.alias_domain_id or self.env.company.alias_domain_id`
        let alias_domain = record_company.recs("alias_domain_id").await?;
        let alias_domain = if !alias_domain.is_empty() {
            alias_domain
        } else {
            let own = record.recs("alias_domain_id").await?;
            if !own.is_empty() {
                own
            } else {
                recs.env().company().await?.recs("alias_domain_id").await?
            }
        };
        alias_domain_values.push((record, alias_domain));
    }
    Ok(alias_domain_values)
}

method! {
    /// `_alias_get_creation_values(self)` (mail_alias_mixin_optional.py:186):
    /// return values to create an alias, or to write on the alias after its
    /// creation.
    pub async fn _alias_get_creation_values(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // Python: `'alias_parent_thread_id': self.id if self.id else False`
        let parent_thread_id = id_or_false(recs)?;
        // Python: `'alias_parent_model_id': self.env['ir.model']._get_id(self._name)`
        let parent_model_id = call_value(&recs.model("ir.model"), "_get_id", &[v!(recs.model_name())], &Object::new()).await?;
        let mut values = vals! {
            "alias_parent_thread_id": parent_thread_id,
            "alias_parent_model_id": parent_model_id,
        };
        if let Some(default_domain_id) = recs.env().context().get("default_alias_domain_id") {
            values.insert("alias_domain_id".to_string(), default_domain_id.clone());
        }
        Ok(Ret::Value(Value::Object(values)))
    }
}

method! {
    /// `_alias_filter_fields(self, values, filters=False)`
    /// (mail_alias_mixin_optional.py:198), `@api.model`: split the vals dict
    /// into two dictionnary of vals, one for alias field and the other for
    /// other fields.
    ///
    /// The pair of dicts travels as a two-item list (contract §13).
    pub async fn _alias_filter_fields(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values_value: Value = p.get("values", Value::Null)?;
        let filters: Option<Value> = p.opt("filters")?;
        let _rest = p.remaining();
        let values = Object::from_value(&values_value)?;
        // Python: `if not filters: filters = self.env['mail.alias']._fields.keys()`
        let filters: Vec<String> = match filters {
            Some(filters) if filters.is_truthy() => filters
                .as_slice()
                .map(|items| items.iter().filter_map(|v| v.as_str().map(String::from)).collect())
                .unwrap_or_default(),
            _ => recs.model("mail.alias").class().fields.keys().cloned().collect(),
        };
        let mut alias_values = Object::new();
        let mut record_values = Object::new();
        for (fname, value) in &values {
            if filters.iter().any(|filter| filter == fname) {
                alias_values.insert(fname.clone(), value.clone());
            } else {
                record_values.insert(fname.clone(), value.clone());
            }
        }
        Ok(Ret::Value(v!([Value::Object(alias_values), Value::Object(record_values)])))
    }
}

/// The company ids a prefetch set carries (`with_prefetch` takes `Id`s).
fn ids_of_prefetch(ids: &[i64]) -> Vec<Id> {
    ids.iter().copied().map(Id::Db).collect()
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use odoo_orm::environments::Environment;
    use odoo_orm::fields::{FieldArgs, FieldType};

    #[test]
    fn test_meta_describes_the_python_class() {
        let def = MailAliasMixinOptional;
        assert_eq!(def.module(), "mail");
        let meta = def.meta();
        assert_eq!(meta.name.as_deref(), Some("mail.alias.mixin.optional"));
        assert_eq!(meta.description.as_deref(), Some("Email Aliases Mixin (light)"));
        assert!(meta.abstract_);
        assert!(meta.inherits.is_empty());
    }

    #[test]
    fn test_fields_match_the_python_definitions() {
        let fields = MailAliasMixinOptional.fields();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            vec!["alias_id", "alias_name", "alias_domain_id", "alias_domain", "alias_defaults", "alias_email"]
        );
        let field = |name: &str| fields.iter().find(|f| f.name == name).unwrap();
        // alias_id = fields.Many2one('mail.alias', string='Alias', ondelete='restrict',
        //                            required=False, copy=False, index='btree_not_null')
        let alias_id = field("alias_id");
        assert_eq!(alias_id.ty, FieldType::Many2one);
        assert_eq!(alias_id.comodel(), Some("mail.alias"));
        assert_eq!(alias_id.string.as_deref(), Some("Alias"));
        let FieldArgs::Many2one { ondelete, .. } = &alias_id.args else {
            panic!("alias_id is a Many2one");
        };
        assert_eq!(ondelete.as_deref(), Some("restrict"));
        assert_eq!(alias_id.required, Some(false));
        assert_eq!(alias_id.copy, Some(false));
        assert_eq!(alias_id.index, Some(IndexSpec::BTreeNotNull));
        // the related fields
        assert_eq!(field("alias_name").related.as_deref(), Some("alias_id.alias_name"));
        assert_eq!(field("alias_name").readonly, Some(false));
        assert_eq!(field("alias_domain_id").related.as_deref(), Some("alias_id.alias_domain_id"));
        assert_eq!(field("alias_domain_id").string.as_deref(), Some("Alias Domain"));
        assert_eq!(field("alias_domain").string.as_deref(), Some("Alias Domain Name"));
        assert_eq!(field("alias_defaults").related.as_deref(), Some("alias_id.alias_defaults"));
        // alias_email = fields.Char('Email Alias', compute='_compute_alias_email', search='_search_alias_email')
        let alias_email = field("alias_email");
        assert_eq!(alias_email.string.as_deref(), Some("Email Alias"));
        assert!(matches!(&alias_email.compute, Some(odoo_orm::fields::MethodSpec::Name("_compute_alias_email"))));
        assert!(matches!(&alias_email.search, Some(odoo_orm::fields::MethodSpec::Name("_search_alias_email"))));
    }

    #[test]
    fn test_methods_match_the_python_definitions() {
        let methods = MailAliasMixinOptional.methods();
        let names: Vec<&str> = methods.iter().map(|m| m.name).collect();
        assert_eq!(
            names,
            vec![
                "_compute_alias_email",
                "_search_alias_email",
                "create",
                "write",
                "unlink",
                "copy_data",
                "_require_new_alias",
                "_alias_get_alias_domain_id",
                "_alias_get_creation_values",
                "_alias_filter_fields",
            ]
        );
        let method = |name: &str| methods.iter().find(|m| m.name == name).unwrap();
        // @api.depends('alias_domain', 'alias_name')
        let compute = method("_compute_alias_email");
        assert_eq!(compute.flags.depends, vec!["alias_domain", "alias_name"]);
        // @api.model_create_multi / @api.model
        assert!(method("create").flags.create_multi);
        assert!(method("_require_new_alias").flags.model);
        assert!(method("_alias_filter_fields").flags.model);
    }

    #[test]
    fn test_alias_writeable_fields_match_the_python_constant() {
        assert_eq!(
            ALIAS_WRITEABLE_FIELDS,
            ["alias_domain_id", "alias_name", "alias_contact", "alias_defaults", "alias_bounced_content"]
        );
    }

    #[tokio::test]
    async fn test_search_alias_email_builds_the_related_domain() {
        // `_search_alias_email(operator, operand)` on a bare model class (no
        // database involved): the domain leaves are built and returned in
        // their legacy form.
        let registry = Arc::new(odoo_orm::registry::Registry::init("test_db", Vec::new()));
        let env = Environment::detached(registry);
        let class = Arc::new(odoo_orm::model_class::ModelClass::new(
            "mail.alias.mixin.optional",
            ModelMeta::new("mail.alias.mixin.optional"),
        ));
        let recs = Records::new(env, class, ());
        let chain = Arc::new(odoo_orm::model_class::MethodChain::from_methods(vec![Method::new(
            "_search_alias_email",
            _search_alias_email,
        )]));

        let ret = _search_alias_email(
            &recs,
            &[v!("like"), v!("info@example.com")],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(Arc::clone(&chain), 0),
        )
        .await
        .unwrap();
        let Ret::Value(domain_value) = ret else {
            panic!("expected a domain value");
        };
        let domain = Domain::new(&domain_value).unwrap();
        let legacy = domain.iter_legacy();
        assert_eq!(
            legacy.first().and_then(Value::as_slice).map(|leaf| leaf[0].as_str()),
            Some(Some("alias_id.alias_full_name")),
        );

        // a negative operator is a `NotImplemented` in Python — the port
        // raises the equivalent `TypeError` internal error
        let err = _search_alias_email(
            &recs,
            &[v!("not like"), v!("info@example.com")],
            &Object::new(),
            &mut odoo_orm::method::MethodCtx::new(Arc::clone(&chain), 0),
        )
        .await
        .unwrap_err();
        assert!(err.to_string().contains("TypeError"), "{err}");
    }
}
