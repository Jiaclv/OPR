//! `res_partner.py` -- the defaults, `write` / `create` and lookup methods of
//! `ResPartner` whose `def` lies in lines 132-1399 (unit base-res-partner):
//! `_default_category` (286) and `default_get` (290), the `tz` default (313),
//! `_clean_website` (951), `write` (985), `create` (1061),
//! `_unlink_except_user` (1099), `_load_records_create` (1114),
//! `_create_parent_from_name` (1152), `_create_contact_parent_company` (1173),
//! `open_commercial_entity` (1178), `name_create` (1229), `find_or_create`
//! (1252), `address_get` (1278) and `view_header_get` (1318).

use std::collections::HashSet;

use odoo::prelude::*;
use odoo_orm::fields_selection;
use odoo_orm::method;
use odoo_orm::prelude::*;
use odoo_orm::records::ContextReplace;

use super::{ret_value, ParsedUrl};

method! {
    /// `_default_category(self)` (res_partner.py:286).
    pub async fn default_category(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let category_id = recs.env().context().get("category_id").and_then(Value::as_i64);
        Ok(Ret::Records(recs.model("res.partner.category").browse(
            category_id.map(Id::Db).into_iter().collect::<Vec<Id>>(),
        )))
    }
}

method! {
    /// The `tz` field default (res_partner.py:313):
    /// `default=lambda self: self.env.context.get('tz')`.
    pub async fn default_tz(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        Ok(Ret::Value(recs.env().context().get("tz").cloned().unwrap_or(Value::Null)))
    }
}

method! {
    /// `default_get(self, fields)` (res_partner.py:290).
    ///
    /// Add the company of the parent as default if we are creating a child partner.
    pub async fn default_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let fields: Vec<String> = p.get("fields", Vec::new())?;
        p.done()?;
        let values = cx.call_super(recs, args, kwargs).await?;
        let Ret::Value(mut values) = values else {
            return Err(OdooError::internal("default_get did not return a dict"));
        };
        let values_object = values
            .as_object_mut()
            .ok_or_else(|| OdooError::internal("default_get did not return a dict"))?;
        if fields.iter().any(|field| field == "parent_id")
            && values_object.get("parent_id").is_some_and(Value::is_truthy)
        {
            let parent_id = values_object.get("parent_id").cloned().unwrap_or(Value::Null);
            let parent = recs.browse(vec![Id::from_value(&parent_id)?]);
            // Python: `values['company_id'] = parent.company_id.id` -- `None`
            // when the parent has no company
            let company_id = parent.get("company_id").await?;
            values_object.insert("company_id".to_string(), company_id);
        }
        // protection for `default_type` values leaking from menu action context (e.g. for crm's email)
        if fields.iter().any(|field| field == "type") && values_object.get("type").is_some_and(Value::is_truthy) {
            let type_field = recs.class().get_field("type")?;
            let allowed = fields_selection::selection_get_values(type_field, recs).await?;
            let current = values_object.get("type").and_then(Value::as_str);
            if !current.is_some_and(|current| allowed.iter().any(|allowed| allowed == current)) {
                values_object.insert("type".to_string(), v!("contact"));
            }
        }
        Ok(Ret::Value(values))
    }
}

method! {
    /// `_clean_website(self, website)` (res_partner.py:951).
    pub async fn _clean_website(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let website: String = p.get("website", String::new())?;
        p.done()?;
        Ok(Ret::Value(Value::from(clean_website(&website))))
    }
}

/// The body of `_clean_website`, as a pure function (`urls.url_parse` of
/// werkzeug and its `replace`/`to_url`, see [`ParsedUrl`]).
pub(crate) fn clean_website(website: &str) -> String {
    let url = ParsedUrl::parse(website);
    if !url.scheme.is_empty() {
        return website.to_string();
    }
    let mut url = url;
    if url.netloc.is_empty() {
        // Python: `url = url.replace(netloc=url.path, path='')`
        url.netloc = std::mem::take(&mut url.path);
    }
    // Python: `url.replace(scheme='http').to_url()`
    url.scheme = "http".to_string();
    url.to_url()
}

method! {
    /// `write(self, vals)` (res_partner.py:985).
    pub async fn partner_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        let mut vals = vals;
        // Python: `self._clean_additional_identifiers(vals)` -- the method
        // (res_partner.py:1892) belongs to unit base-res-partner-2 and cleans
        // the dict *in place*, which the calling convention cannot observe;
        // see the status file ("For the integrator").
        recs.call("_clean_additional_identifiers", &[Value::Object(vals.clone())], &Object::new()).await?;
        if matches!(vals.get("active"), Some(Value::Bool(false))) {
            // DLE: It should not be necessary to modify this to make work the ORM. The problem was just the recompute
            // of partner.user_ids when you create a new user for this partner, see test test_70_archive_internal_partners
            // You modified it in a previous commit, see original commit of this:
            // https://github.com/odoo/odoo/commit/9d7226371730e73c296bcc68eb1f856f82b0b4ed
            //
            // RCO: when creating a user for partner, the user is automatically added in partner.user_ids.
            // This is wrong if the user is not active, as partner.user_ids only returns active users.
            // Hence this temporary hack until the ORM updates inverse fields correctly.
            recs.invalidate_recordset(Some(&["user_ids"]), false).await?;
            let users = recs
                .model("res.users")
                .sudo(true)
                .search(
                    &v!([
                        v!(["partner_id", "in", Value::from_vec(recs.int_ids()?.into_iter().map(Value::from).collect::<Vec<_>>())]),
                        v!(["active", "=", true]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            if !users.is_empty() {
                let names = users
                    .mapped("display_name")
                    .await?
                    .iter()
                    .map(Value::to_string)
                    .collect::<Vec<_>>()
                    .join(", ");
                if users.sudo(false).has_access("write").await? {
                    let error_msg = format!(
                        "You cannot archive contacts linked to an active user.\n\
                         You first need to archive their associated user.\n\n\
                         Linked active users : {names}"
                    );
                    let action = ret_value(users.call("_action_show", &[], &Object::new()).await?, "_action_show")?;
                    return Err(OdooError::RedirectWarning {
                        message: error_msg,
                        action,
                        button_text: "Go to users".to_string(),
                        additional_context: null,
                    });
                } else {
                    return Err(OdooError::validation(format!(
                        "You cannot archive contacts linked to an active user.\n\
                         Ask an administrator to archive their associated user first.\n\n\
                         Linked active users :\n{names}"
                    )));
                }
            }
        }
        if vals.get("website").is_some_and(Value::is_truthy) {
            let cleaned = clean_website(vals.get("website").and_then(Value::as_str).unwrap_or_default());
            vals.insert("website".to_string(), Value::from(cleaned));
        }
        if vals.get("type").is_some_and(|type_| !type_.is_truthy()) {
            // prevent to lose the contact type as we need one in most functional addons, but do not force reset to contact.
            vals.shift_remove("type");
        }
        if vals.get("name").is_some_and(Value::is_truthy) {
            let new_name = vals.get("name").cloned().unwrap_or(Value::Null);
            for partner in recs.iter() {
                for bank in partner.recs("bank_ids").await?.iter() {
                    // Python: `if bank.holder_name == partner.name:`
                    if bank.get("holder_name").await?.py_eq(&partner.get("name").await?) {
                        let write_vals = vals! {"holder_name": new_name.clone()};
                        bank.sudo(true).call("write", &[Value::Object(write_vals)], &Object::new()).await?;
                    }
                }
            }
        }

        // filter to keep only really updated values -> field synchronize goes through
        // partner tree and we should avoid infinite loops in case same value is
        // updated due to cycles. Use case: updating a property field, which updated
        // a computed field, which has an inverse writing the same value on property
        // field. Yay.
        let mut pre_values_list: Vec<Object> = Vec::with_capacity(recs.len());
        for partner in recs.iter() {
            let mut pre_values = Object::new();
            for fname in vals.keys() {
                pre_values.insert(fname.clone(), partner.get(fname).await?);
            }
            pre_values_list.push(pre_values);
        }

        // res.partner must only allow to set the company_id of a partner if it
        // is the same as the company of all users that inherit from this partner
        // (this is to allow the code from res_users to write to the partner!) or
        // if setting the company_id to False (this is compatible with any user
        // company)
        if let Some(company_id_value) = vals.get("company_id").cloned() {
            for partner in recs.iter() {
                if company_id_value.is_truthy() {
                    let user_ids = partner.recs("user_ids").await?;
                    if !user_ids.is_empty() {
                        let companies = user_ids.recs("company_id").await?;
                        let company = recs.model("res.company").browse(vec![Id::from_value(&company_id_value)?]);
                        // Python: `len(companies) > 1 or company not in companies`
                        let mut ids: Vec<Id> = companies.ids().to_vec();
                        ids.dedup();
                        if ids.len() > 1 || !companies.ids().contains(&company.ids()[0]) {
                            return Err(OdooError::user(
                                "The selected company is not compatible with the companies of the related user(s)",
                            ));
                        }
                    }
                }
                if !partner.recs("child_ids").await?.is_empty() {
                    let child_vals = vals! {"company_id": company_id_value.clone()};
                    partner
                        .recs("child_ids")
                        .await?
                        .call("write", &[Value::Object(child_vals)], &Object::new())
                        .await?;
                }
            }
        }
        let result = cx.call_super(recs, &[Value::Object(vals.clone())], kwargs).await?;
        let env_user_ids = recs.env().user().ids().to_vec();
        for (partner, pre_values) in recs.iter().zip(pre_values_list.iter()) {
            let internal_users = partner
                .recs("user_ids")
                .await?
                .filtered(|user| {
                    let env_user_ids = env_user_ids.clone();
                    Box::pin(async move {
                        let is_internal = ret_value(user.call("_is_internal", &[], &Object::new()).await?, "_is_internal")?;
                        let is_env_user = user.ids() == env_user_ids;
                        Ok(is_internal.is_truthy() && !is_env_user)
                    })
                })
                .await?;
            if !internal_users.is_empty() {
                internal_users.check_access("write").await?;
            }
            // Python: `updated = {fname: fvalue for fname, fvalue in vals.items() if partner[fname] != pre_values.get(fname)}`
            let mut updated = Object::new();
            for (fname, fvalue) in &vals {
                if !partner.get(fname).await?.py_eq(pre_values.get(fname).unwrap_or(&Value::Null)) {
                    updated.insert(fname.clone(), fvalue.clone());
                }
            }
            if updated.contains_key("parent_id") && pre_values.get("parent_id").is_some_and(Value::is_truthy) {
                let commercial = partner.recs("commercial_partner_id").await?;
                let pre_parent_id = pre_values.get("parent_id").cloned().unwrap_or(Value::Null);
                let pre_parent = recs.browse(vec![Id::from_value(&pre_parent_id)?]);
                let pre_commercial = pre_parent.recs("commercial_partner_id").await?;
                // Python: `partner.commercial_partner_id not in (partner, pre_values['parent_id'].commercial_partner_id)`
                let in_either = commercial.ids() == partner.ids() || commercial.ids() == pre_commercial.ids();
                if !in_either {
                    // synced values still come from the previous commercial entity
                    let synced = ret_value(
                        partner.call("_synced_commercial_fields", &[], &Object::new()).await?,
                        "_synced_commercial_fields",
                    )?;
                    let mut stale = Object::new();
                    for fname in synced.as_slice().unwrap_or_default() {
                        let Some(fname) = fname.as_str() else { continue };
                        if partner.get(fname).await?.is_truthy() && !commercial.get(fname).await?.is_truthy() {
                            stale.insert(fname.to_string(), v!(false));
                        }
                    }
                    if !stale.is_empty() {
                        // Python: `super(ResPartner, partner).write(...)` -- the
                        // base implementation, without the res.partner override
                        partner.write(stale).await?;
                    }
                }
            }
            if !updated.is_empty() {
                partner.call("_fields_sync", &[Value::Object(updated)], &Object::new()).await?;
            }
        }
        Ok(result)
    }
}

method! {
    /// `create(self, vals_list)` (res_partner.py:1061).
    pub async fn partner_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_values: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let mut vals_list: Vec<Object> = vals_list_values
            .into_iter()
            .map(|vals| vals.as_object().cloned().unwrap_or_default())
            .collect();
        if recs.env().context().get("import_file").is_some_and(Value::is_truthy) {
            // Python fixes the dicts of vals_list in place; the port returns
            // the cleaned list instead (see the status file)
            let cleaned = recs
                .call(
                    "_check_import_consistency",
                    &[Value::from_vec(vals_list.iter().map(|vals| Value::Object(vals.clone())).collect::<Vec<_>>())],
                    &Object::new(),
                )
                .await?;
            if let Ret::Value(Value::Array(cleaned)) = cleaned {
                vals_list = cleaned
                    .into_iter()
                    .map(|vals| vals.as_object().cloned().unwrap_or_default())
                    .collect();
            }
        }
        for vals in &mut vals_list {
            // Python: `self._clean_additional_identifiers(vals)` -- see the
            // note in `partner_write` (in-place mutation, unit base-res-partner-2)
            recs.call("_clean_additional_identifiers", &[Value::Object(vals.clone())], &Object::new()).await?;
            if vals.get("website").is_some_and(Value::is_truthy) {
                let cleaned = clean_website(vals.get("website").and_then(Value::as_str).unwrap_or_default());
                vals.insert("website".to_string(), Value::from(cleaned));
            }
            if vals.get("type").is_some_and(|type_| !type_.is_truthy()) {
                // prevent to lose the contact type as we need one in most functional addons, but do not force reset to contact.
                vals.shift_remove("type");
            }
        }
        let mut create_self = recs.clone();
        if recs.env().context().contains_key("default_user_ids") {
            // default_user_ids targets other models (e.g. task assignees); as
            // user_ids is the inverse of res.users.partner_id, applying it here
            // would re-link those users to the new partner
            let mut context = recs.env().context().clone();
            context.shift_remove("default_user_ids");
            create_self = recs.with_context(ContextReplace(context));
        }
        // Python: `super(ResPartner, create_self).create(vals_list)` -- the
        // base implementation
        let partners = create_self.create(vals_list.clone()).await?;
        // due to ir.default, compute is not called as there is a default value
        // hence calling the compute manually
        for (partner, values) in partners.iter().zip(vals_list.iter()) {
            if !values.contains_key("lang") {
                partner.call("_compute_lang", &[], &Object::new()).await?;
            }
            if values.get("parent_name").is_some_and(Value::is_truthy) && partner.recs("parent_id").await?.is_empty() {
                // Create parent company if we got 'parent_name'
                let parent_name = values.get("parent_name").cloned().unwrap_or(Value::Null);
                let additional_values = values.get("parent_additional_values").cloned().unwrap_or(Value::Null);
                partner
                    .call("_create_parent_from_name", &[parent_name, additional_values], &Object::new())
                    .await?;
            }
        }

        if recs.env().context().get("_partners_skip_fields_sync").is_some_and(Value::is_truthy) {
            return Ok(Ret::Records(partners));
        }

        for (partner, vals) in partners.iter().zip(vals_list.iter()) {
            let vals = recs._add_missing_default_values(vals.clone()).await?;
            partner.call("_fields_sync", &[Value::Object(vals)], &Object::new()).await?;
        }
        Ok(Ret::Records(partners))
    }
}

method! {
    /// `_unlink_except_user(self)` (res_partner.py:1099).
    pub async fn _unlink_except_user(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let users = recs
            .model("res.users")
            .sudo(true)
            .search(
                &v!([v!(["partner_id", "in", Value::from_vec(recs.int_ids()?.into_iter().map(Value::from).collect::<Vec<_>>())])]),
                0,
                None,
                None,
            )
            .await?;
        if users.is_empty() {
            return Ok(Ret::None); // no linked user, operation is allowed
        }
        let names = users
            .mapped("display_name")
            .await?
            .iter()
            .map(Value::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        if recs.model("res.users").sudo(false).has_access("write").await? {
            let error_msg = format!(
                "You cannot delete contacts linked to an active user.\n\
                 You should rather archive them after archiving their associated user.\n\n\
                 Linked active users : {names}"
            );
            let action = ret_value(users.call("_action_show", &[], &Object::new()).await?, "_action_show")?;
            Err(OdooError::RedirectWarning {
                message: error_msg,
                action,
                button_text: "Go to users".to_string(),
                additional_context: null,
            })
        } else {
            Err(OdooError::validation(format!(
                "You cannot delete contacts linked to an active user.\n\
                 Ask an administrator to archive their associated user first.\n\n\
                 Linked active users :\n{names}"
            )))
        }
    }
}

method! {
    /// `_load_records_create(self, vals_list)` (res_partner.py:1114).
    pub async fn _load_records_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list_values: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let vals_list: Vec<Object> = vals_list_values
            .into_iter()
            .map(|vals| vals.as_object().cloned().unwrap_or_default())
            .collect();
        let skip_sync = vals! {"_partners_skip_fields_sync": true};
        let partners = recs
            .with_context(ContextReplace(skip_sync))
            ._load_records_create(vals_list.clone())
            .await?;

        // batch up first part of _fields_sync
        // group partners by commercial_partner_id (if not self) and parent_id (if type == contact)
        let mut groups: std::collections::HashMap<(Option<i64>, Option<i64>), Vec<Id>> = std::collections::HashMap::new();
        for (partner, vals) in partners.iter().zip(vals_list.iter()) {
            let mut cp_id: Option<i64> = None;
            if vals.get("parent_id").is_some_and(Value::is_truthy) {
                let commercial = partner.recs("commercial_partner_id").await?;
                if commercial.ids() != partner.ids() {
                    cp_id = commercial.id()?.as_i64();
                }
            }
            let mut add_id: Option<i64> = None;
            let parent = partner.recs("parent_id").await?;
            if !parent.is_empty() && partner.get("type").await?.as_str() == Some("contact") {
                add_id = parent.id()?.as_i64();
            }
            groups.entry((cp_id, add_id)).or_default().push(partner.id()?);
        }

        for ((cp_id, add_id), children) in groups {
            // values from parents (commercial, regular) written to their common children
            let mut to_write = Object::new();
            // commercial fields from commercial partner
            if let Some(cp_id) = cp_id {
                let commercial_fields = ret_value(
                    recs.call("_commercial_fields", &[], &Object::new()).await?,
                    "_commercial_fields",
                )?;
                let ret = recs
                    .sudo(true)
                    .browse(cp_id)
                    .call("_convert_fields_to_values", &[commercial_fields], &Object::new())
                    .await?;
                if let Ret::Value(Value::Object(commercial_vals)) = ret {
                    to_write.extend(commercial_vals);
                }
            }
            // address fields from parent
            if let Some(add_id) = add_id {
                let parent = recs.browse(add_id);
                let address_fields = ret_value(
                    recs.call("_address_fields", &[], &Object::new()).await?,
                    "_address_fields",
                )?;
                for field in address_fields.as_slice().unwrap_or_default() {
                    let Some(fname) = field.as_str() else { continue };
                    let value = parent.get(fname).await?;
                    if value.is_truthy() {
                        // Python: `to_write[f] = v.id if isinstance(v, models.BaseModel) else v`
                        // -- the port's relational `get` already returns ids
                        to_write.insert(fname.to_string(), value);
                    }
                }
            }
            if !to_write.is_empty() {
                recs.sudo(true)
                    .browse(children)
                    .call("write", &[Value::Object(to_write)], &Object::new())
                    .await?;
            }
        }

        // do the second half of _fields_sync the "normal" way
        for (partner, vals) in partners.iter().zip(vals_list.iter()) {
            partner.call("_children_sync", &[Value::Object(vals.clone())], &Object::new()).await?;
            partner.call("_handle_first_contact_creation", &[], &Object::new()).await?;
        }
        Ok(Ret::Records(partners))
    }
}

method! {
    /// `_create_parent_from_name(self, parent_name, additional_values=None)` (res_partner.py:1152).
    ///
    /// Creates a parent form a name, used mainly when creating new partners with
    /// a parent (often a company) consisting in a name only, not yet a record.
    pub async fn _create_parent_from_name(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let parent_name: String = p.get("parent_name", String::new())?;
        let additional_values: Option<Object> = p.opt("additional_values")?;
        p.done()?;
        recs.ensure_one()?;
        if parent_name.is_empty() {
            return Err(OdooError::internal("Parent Name is required at this point"));
        }
        let mut parent_values = vals! {
            "name": parent_name,
            "vat": recs.get("vat").await?,
            "lang": recs.get("lang").await?,
        };
        let address_fields = ret_value(recs.call("_address_fields", &[], &Object::new()).await?, "_address_fields")?;
        let address_vals = ret_value(
            recs.call("_convert_fields_to_values", &[address_fields], &Object::new()).await?,
            "_convert_fields_to_values",
        )?;
        if let Some(address_vals) = address_vals.as_object() {
            for (key, value) in address_vals {
                parent_values.insert(key.clone(), value.clone());
            }
        }
        if let Some(additional_values) = additional_values {
            for (key, value) in &additional_values {
                parent_values.insert(key.clone(), value.clone());
            }
        }
        let parent_company = match recs.call("_create_contact_parent_company", &[Value::Object(parent_values)], &Object::new()).await? {
            Ret::Records(parent_company) => parent_company,
            _ => return Err(OdooError::internal("_create_contact_parent_company did not return a recordset")),
        };
        // Set new company as parent
        let company_id = parent_company.id()?.to_value();
        let commands: Vec<Value> = recs
            .recs("child_ids")
            .await?
            .ids()
            .iter()
            .map(|partner_id| {
                let update_vals = vals! {"parent_id": company_id.clone()};
                Value::Tuple(vec![Value::Int(Command::Update.code()), partner_id.to_value(), Value::Object(update_vals)])
            })
            .collect();
        let write_vals = vals! {"parent_id": company_id, "child_ids": Value::Array(commands)};
        recs.call("write", &[Value::Object(write_vals)], &Object::new()).await?;
        Ok(Ret::Records(parent_company))
    }
}

method! {
    /// `_create_contact_parent_company(self, values)` (res_partner.py:1173).
    ///
    /// Need to avoid recomputation of vies_valid
    pub async fn _create_contact_parent_company(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let values: Object = p.get("values", Object::new())?;
        p.done()?;
        recs.ensure_one()?;
        // Python: `return self.create(values)` -- full dispatch, so the
        // res.partner override runs
        recs.call("create", &[Value::Object(values)], &Object::new()).await
    }
}

method! {
    /// `open_commercial_entity(self)` (res_partner.py:1178).
    ///
    /// Utility method used to add an "Open Company" button in partner views
    pub async fn open_commercial_entity(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let commercial_id = recs
            .recs("commercial_partner_id")
            .await?
            .id()?
            .as_i64()
            .map(Value::Int)
            .unwrap_or(Value::Null);
        let action = vals! {
            "type": "ir.actions.act_window",
            "res_model": "res.partner",
            "view_mode": "form",
            "res_id": commercial_id,
            "target": "current",
        };
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `name_create(self, name)` (res_partner.py:1229).
    ///
    /// Override of orm's name_create method for partners. The purpose is
    /// to handle some basic formats to create partners using the
    /// name_create.
    /// If only an email address is received and that the regex cannot find
    /// a name, the name will have the email value.
    /// If 'force_email' key in context: must find the email address.
    pub async fn partner_name_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let name: String = p.get("name", String::new())?;
        p.done()?;
        let mut self_recs = recs.clone();
        let default_type = recs.env().context().get("default_type").cloned();
        if let Some(default_type) = default_type.filter(Value::is_truthy) {
            let type_field = recs.class().get_field("type")?;
            let allowed = fields_selection::selection_get_values(type_field, recs).await?;
            let known = default_type.as_str().is_some_and(|value| allowed.iter().any(|allowed| allowed == value));
            if !known {
                let mut context = recs.env().context().clone();
                context.shift_remove("default_type");
                self_recs = recs.with_context(ContextReplace(context));
            }
        }
        // odoo.tools.parse_contact_from_email
        let (parsed_name, email_normalized) = odoo_tools::mail::parse_contact_from_email(Some(&name));
        if recs.env().context().get("force_email").is_some_and(Value::is_truthy) && email_normalized.is_empty() {
            return Err(OdooError::validation("Couldn't create contact without email address!"));
        }

        let rec_name = self_recs._rec_name_fallback().to_string();
        let mut create_values = Object::new();
        // Python: `{self._rec_name: name or email_normalized}`
        create_values.insert(
            rec_name,
            if parsed_name.is_empty() { Value::from(email_normalized.clone()) } else { Value::from(parsed_name) },
        );
        if !email_normalized.is_empty() {
            // keep default_email in context
            create_values.insert("email".to_string(), Value::from(email_normalized));
        }
        let partner = match self_recs.call("create", &[Value::Object(create_values)], &Object::new()).await? {
            Ret::Records(partner) => partner,
            _ => return Err(OdooError::internal("create did not return a recordset")),
        };
        let display_name = partner.get("display_name").await?;
        Ok(Ret::Value(v!([partner.id()?.to_value(), display_name])))
    }
}

method! {
    /// `find_or_create(self, email, assert_valid_email=False)` (res_partner.py:1252).
    ///
    /// Find a partner with the given ``email`` or use :meth:`name_create`
    /// to create a new one.
    ///
    /// :param str email: email-like string, which should contain at least one email,
    ///     e.g. ``"Raoul Grosbedon <r.g@grosbedon.fr>"``
    /// :param bool assert_valid_email: raise if no valid email is found
    /// :return: newly created record
    pub async fn find_or_create(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let email: String = p.get("email", String::new())?;
        let assert_valid_email: bool = p.get("assert_valid_email", false)?;
        p.done()?;
        if email.is_empty() {
            return Err(OdooError::internal("An email is required for find_or_create to work"));
        }

        let (parsed_name, parsed_email_normalized) = odoo_tools::mail::parse_contact_from_email(Some(&email));
        if parsed_email_normalized.is_empty() && assert_valid_email {
            return Err(OdooError::internal("A valid email is required for find_or_create to work properly."));
        }

        if !parsed_email_normalized.is_empty() {
            let partners = recs
                .search(&v!([v!(["email", "=ilike", parsed_email_normalized.as_str()])]), 0, Some(1), None)
                .await?;
            if !partners.is_empty() {
                return Ok(Ret::Records(partners));
            }
        }

        let rec_name = recs._rec_name_fallback().to_string();
        let mut create_values = Object::new();
        create_values.insert(
            rec_name,
            if parsed_name.is_empty() {
                Value::from(parsed_email_normalized.clone())
            } else {
                Value::from(parsed_name)
            },
        );
        if !parsed_email_normalized.is_empty() {
            // keep default_email in context
            create_values.insert("email".to_string(), Value::from(parsed_email_normalized));
        }
        recs.call("create", &[Value::Object(create_values)], &Object::new()).await
    }
}

method! {
    /// `address_get(self, adr_pref=None)` (res_partner.py:1278).
    ///
    /// Find contacts/addresses of the right type(s) by doing a depth-first-search
    /// through descendants within company boundaries (stop at entities flagged ``is_company``)
    /// then continuing the search at the ancestors that are within the same company boundaries.
    /// Defaults to partners of type ``'default'`` when the exact type is not found, or to the
    /// provided partner itself if no type ``'default'`` is found either.
    pub async fn address_get(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let adr_pref: Option<Vec<String>> = p.opt("adr_pref")?;
        p.done()?;
        let mut adr_pref: Vec<String> = adr_pref.unwrap_or_default();
        // Python: `adr_pref = set(adr_pref or [])`
        let mut seen = HashSet::new();
        adr_pref.retain(|pref| seen.insert(pref.clone()));
        if !adr_pref.iter().any(|pref| pref == "contact") {
            adr_pref.push("contact".to_string());
        }
        let mut result: Object = Object::new();
        let mut visited: HashSet<Id> = HashSet::new();
        for partner in recs.iter() {
            let mut current_partner = partner.clone();
            loop {
                let mut to_scan: Vec<Records> = vec![current_partner.clone()];
                // Scan descendants, DFS
                while !to_scan.is_empty() {
                    let record = to_scan.remove(0);
                    visited.insert(record.id()?);
                    let record_type = record.get("type").await?.as_str().map(str::to_string);
                    if let Some(record_type) = record_type {
                        if adr_pref.iter().any(|pref| pref == &record_type) && !result.contains_key(&record_type) {
                            result.insert(record_type, record.id()?.to_value());
                        }
                    }
                    if result.len() == adr_pref.len() {
                        return Ok(Ret::Value(Value::Object(result)));
                    }
                    record.fetch(Some(&["type", "child_ids", "is_company", "parent_id"])).await?;
                    let children = record.recs("child_ids").await?;
                    let mut next_scan: Vec<Records> = Vec::new();
                    for child in children.iter() {
                        if !visited.contains(&child.id()?) && !child.get("is_company").await?.is_truthy() {
                            next_scan.push(child);
                        }
                    }
                    // Python: `[c for c in record.child_ids if c not in visited if not c.is_company] + to_scan`
                    next_scan.extend(to_scan);
                    to_scan = next_scan;
                }

                // Continue scanning at ancestor if current_partner is not a commercial entity
                let is_company = current_partner.get("is_company").await?.is_truthy();
                let parent = current_partner.recs("parent_id").await?;
                if is_company || parent.is_empty() {
                    break;
                }
                current_partner = parent;
            }
        }

        // default to type 'contact' or the partner itself
        // Python: `default = result.get('contact', self.id or False)`
        let default_id = result
            .get("contact")
            .cloned()
            .unwrap_or_else(|| recs.id().map(|id| id.to_value()).unwrap_or(Value::Bool(false)));
        for adr_type in &adr_pref {
            result.entry(adr_type.clone()).or_insert_with(|| default_id.clone());
        }
        Ok(Ret::Value(Value::Object(result)))
    }
}

method! {
    /// `view_header_get(self, view_id, view_type)` (res_partner.py:1318).
    pub async fn view_header_get(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let view_id: Option<Value> = p.opt("view_id")?;
        let view_type: Option<String> = p.opt("view_type")?;
        let _ = (&view_id, &view_type);
        if let Some(category_id) = recs.env().context().get("category_id").filter(|value| value.is_truthy()) {
            let category = recs.model("res.partner.category").browse(vec![Id::from_value(category_id)?]);
            let name = category.get("name").await?.to_string();
            // Python: `_('Partners: %(category)s', category=...)`
            return Ok(Ret::Value(Value::from(format!("Partners: {name}"))));
        }
        cx.call_super(recs, args, kwargs).await
    }
}
