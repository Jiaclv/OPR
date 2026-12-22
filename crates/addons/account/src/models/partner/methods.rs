//! Port of the non-compute methods of the `ResPartner` accounting extension
//! (`odoo/addons/account/models/partner.py`): the commercial-partner helpers,
//! the actions, the identifier checks, `write` / `create`, the rank
//! increases and the delete guard.

use odoo::prelude::*;
use odoo_orm::environments::Environment;
use odoo_orm::fields::field_key;
use odoo_orm::method;
use odoo_orm::prelude::*;

use super::{db_id, ids_value_list, i64_of, id_or_false, ret_value};

/// `record.id`: the id `Value` of a singleton (`False` for the empty
/// recordset, like Python; an error for a multi-recordset, like
/// `Expected singleton`).
fn single_id_or_false(recs: &Records) -> OdooResult<Value> {
    match recs.len() {
        0 => Ok(Value::Bool(false)),
        1 => Ok(Value::Int(db_id(&recs.id()?)?)),
        _ => Err(recs.ensure_one().unwrap_err()),
    }
}

method! {
    /// `_find_accounting_partner(self, partner)` (partner.py:783): find the
    /// partner for which the accounting entries will be created.
    pub async fn _find_accounting_partner(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_value: Value = p.get("partner", Value::Bool(false))?;
        p.done()?;
        let partner = super::recs_of_value(&partner_value, recs, "res.partner");
        Ok(Ret::Records(partner.recs("commercial_partner_id").await?))
    }
}

method! {
    /// `_commercial_fields(self)` (partner.py:788), `@api.model`: the fields
    /// managed by the commercial entity, extended with the accounting ones.
    pub async fn _commercial_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // super(ResPartner, self)._commercial_fields()
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut fields: Vec<Value> = match ret {
            Ret::Value(value) => value.as_slice().unwrap_or_default().to_vec(),
            _ => Vec::new(),
        };
        for name in [
            "property_account_payable_id",
            "property_account_receivable_id",
            "property_account_position_id",
            "property_payment_term_id",
            "property_supplier_payment_term_id",
            "credit_limit",
        ] {
            fields.push(v!(name));
        }
        Ok(Ret::Value(Value::from_vec(fields)))
    }
}

method! {
    /// `action_view_partner_invoices(self)` (partner.py:793).
    pub async fn action_view_partner_invoices(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.ensure_one()?;
        let mut action = super::call_object(
            &recs.model("ir.actions.actions"),
            "_for_xml_id",
            &[v!("account.action_move_out_invoice_type")],
            &Object::new(),
        )
        .await?;
        let all_child = recs
            .with_context(vals! {"active_test": false})
            .search(&v!([v!(["id", "child_of", Value::from_vec(ids_value_list(recs)?)])]), 0, None, None)
            .await?;
        action.insert(
            "domain".into(),
            v!([
                v!(["move_type", "in", v!(["out_invoice", "out_refund"])]),
                v!(["partner_id", "in", super::rec_ids_value(&all_child)?]),
            ]),
        );
        action.insert(
            "context".into(),
            v!({
                "default_move_type": "out_invoice",
                "move_type": "out_invoice",
                "journal_type": "sale",
                "search_default_unpaid": 1,
                "search_default_posted": 1,
            }),
        );
        Ok(Ret::Value(Value::Object(action)))
    }
}

method! {
    /// `_has_invoice(self, partner_domain)` (partner.py:804).
    pub async fn _has_invoice(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let partner_domain: Value = p.get("partner_domain", Value::Bool(false))?;
        p.done()?;
        recs.ensure_one()?;
        // Domain.AND([partner_domain, [('move_type', 'in', ...), ('state', '=', 'posted')]])
        // — the list concatenation is the legacy form of the same AND node
        let mut full_domain: Vec<Value> = partner_domain.as_slice().unwrap_or_default().to_vec();
        full_domain.push(v!(["move_type", "in", v!(["out_invoice", "out_refund"])]));
        full_domain.push(v!(["state", "=", "posted"]));
        let invoice = recs
            .model("account.move")
            .sudo(true)
            .search(&Value::from_vec(full_domain), 0, Some(1), None)
            .await?;
        Ok(Ret::Value(Value::Bool(!invoice.is_empty())))
    }
}

method! {
    /// `_can_edit_country(self)` (partner.py:818): can't edit `country_id` if
    /// there is (non draft) issued invoices.
    pub async fn _can_edit_country(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // super()._can_edit_country()
        let super_ok = ret_value(cx.call_super(recs, args, kwargs).await?, "res.partner._can_edit_country")?.is_truthy();
        let has_invoice = ret_value(
            recs
                .call(
                    "_has_invoice",
                    &[v!([v!(["partner_id", "=", single_id_or_false(recs)?])])],
                    &Object::new(),
                )
                .await?,
            "res.partner._has_invoice",
        )?
        .is_truthy();
        Ok(Ret::Value(Value::Bool(super_ok && !has_invoice)))
    }
}

method! {
    /// `_has_confirmed_documents(self)` (partner.py:824): return `True` if
    /// there is (non draft) issued invoices.
    pub async fn _has_confirmed_documents(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // super()._has_confirmed_documents()
        let super_ok = ret_value(cx.call_super(recs, args, kwargs).await?, "res.partner._has_confirmed_documents")?.is_truthy();
        let commercial_partner = recs.recs("commercial_partner_id").await?;
        let has_invoice = ret_value(
            recs.call(
                "_has_invoice",
                &[v!([v!(["partner_id", "child_of", id_or_false(&commercial_partner)?])])],
                &Object::new(),
            )
            .await?,
            "res.partner._has_invoice",
        )?
        .is_truthy();
        Ok(Ret::Value(Value::Bool(super_ok || has_invoice)))
    }
}

method! {
    /// `_check_identifier_combination(self)` (partner.py:831),
    /// `@api.constrains('additional_identifiers', 'vat')`: a partner cannot
    /// combine an individual identifier (citizen number) with a company
    /// identifier (tax or enterprise number).
    pub async fn _check_identifier_combination(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        for partner in recs.iter() {
            // identifiers = partner.additional_identifiers or {}
            let identifiers_value = partner.get("additional_identifiers").await?;
            let empty = Object::new();
            let identifiers = identifiers_value.as_object().unwrap_or(&empty);
            let mut individual: Option<String> = None;
            for key in identifiers.keys() {
                let is_individual = ret_value(
                    partner.call("_is_individual_identifier", &[v!(key)], &Object::new()).await?,
                    "res.partner._is_individual_identifier",
                )?
                .is_truthy();
                if is_individual {
                    individual = Some(key.clone());
                    break;
                }
            }
            let Some(individual) = individual else {
                continue;
            };
            let mut company: Option<String> = None;
            for key in identifiers.keys() {
                let is_company = ret_value(
                    partner.call("_is_company_identifier", &[v!(key)], &Object::new()).await?,
                    "res.partner._is_company_identifier",
                )?
                .is_truthy();
                if is_company {
                    company = Some(key.clone());
                    break;
                }
            }
            if company.is_none() {
                let vat = partner.get("vat").await?;
                if vat.is_truthy() && !odoo_tools::partner_identifiers::is_identifier_void(vat.as_str().unwrap_or_default()) {
                    let country_code = partner.get("country_code").await?.to_string();
                    // get_tin_metadata_of_country(partner.country_code).get('key', 'TIN')
                    company = Some(
                        odoo_tools::partner_identifiers::get_tin_metadata_of_country(&country_code)
                            .map(|(key, _metadata)| key.to_string())
                            .unwrap_or_else(|| "TIN".to_string()),
                    );
                }
            }
            if let Some(company) = company {
                let individual_label = identifier_label(&partner, &individual).await?;
                let company_label = identifier_label(&partner, &company).await?;
                return Err(OdooError::validation(format!(
                    "A partner cannot have both an individual identifier ({individual_label}) and a company identifier ({company_label})."
                )));
            }
        }
        Ok(Ret::None)
    }
}

/// `str(partner._get_identifier_label(key) or key)`.
async fn identifier_label(partner: &Records, key: &str) -> OdooResult<String> {
    let label = ret_value(
        partner.call("_get_identifier_label", &[v!(key)], &Object::new()).await?,
        "res.partner._get_identifier_label",
    )?;
    if label.is_truthy() {
        Ok(label.to_string())
    } else {
        Ok(key.to_string())
    }
}

method! {
    /// `_get_portal_additional_identifiers_whitelist(self, company=None, country=None)`
    /// (partner.py:851), `@api.model`: returns the additional identifier keys
    /// that should be exposed on the portal and eCommerce checkout address
    /// forms. TO BE OVERRIDDEN.
    pub async fn _get_portal_additional_identifiers_whitelist(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let _company: Value = p.opt("company")?.unwrap_or(Value::Bool(false));
        let _country: Value = p.opt("country")?.unwrap_or(Value::Bool(false));
        p.done()?;
        // return set() — the port returns a list (see the status file)
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `write(self, vals)` (partner.py:858).
    pub async fn partner_write(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals: Object = p.get("vals", Object::new())?;
        p.done()?;
        // parent_write = self.filtered(lambda partner: partner.parent_id.id != vals["parent_id"])
        let mut parent_write = recs.browse(());
        if let Some(target) = vals.get("parent_id").cloned() {
            parent_write = recs
                .filtered(|partner| {
                    let target = target.clone();
                    Box::pin(async move {
                        let parent = partner.recs("parent_id").await?;
                        let parent_id = single_id_or_false(&parent)?;
                        Ok(parent_id != target)
                    })
                })
                .await?;
        }

        let mut partner2move_lines = None;
        if !parent_write.is_empty() {
            let move_lines = recs
                .sudo(true)
                .model("account.move.line")
                .search(&v!([v!(["partner_id", "in", super::rec_ids_value(&parent_write)?])]), 0, None, None)
                .await?;
            let grouped = move_lines.grouped_field("partner_id").await?;
            let parent_id = vals.get("parent_id").cloned().unwrap_or(Value::Bool(false));
            let parent_vat = recs.model("res.partner").browse(super::ids_of_value(&parent_id)).get("vat").await?;
            // if partner2move_lines and vals['parent_id'] and any(
            //     (partner.vat or '') != (parent_vat or '') for partner in parent_write)
            if !grouped.is_empty() && parent_id.is_truthy() {
                let parent_vat = parent_vat.as_str().unwrap_or_default();
                for partner in parent_write.iter() {
                    let vat = partner.get("vat").await?;
                    if vat.as_str().unwrap_or_default() != parent_vat {
                        let vat_label = recs.get("vat_label").await?.to_string();
                        return Err(OdooError::user(format!(
                            "You cannot set a partner as an invoicing address of another if they have a different {vat_label}."
                        )));
                    }
                }
            }
            partner2move_lines = Some(grouped);
        }

        // res = super().write(vals)
        cx.call_super(recs, args, kwargs).await?;

        if let Some(partner2move_lines) = partner2move_lines {
            for (_key, (_value, move_lines)) in partner2move_lines {
                // Python: `partner` is the move lines' `partner_id`
                let partner = move_lines.recs("partner_id").await?;
                partner.call("_compute_commercial_partner", &[], &Object::new()).await?;
                let commercial_partner = partner.recs("commercial_partner_id").await?;
                // Make sure to write on all the lines at the same time to avoid
                // breaking the reconciliation check
                let mut ctx = Object::new();
                ctx.insert("bypass_lock_check".into(), super::BYPASS_LOCK_CHECK());
                move_lines
                    .with_context(ctx)
                    .set("partner_id", id_or_false(&commercial_partner)?)
                    .await?;

                // Update the commercial partner on account.move that were
                // *entirely* dedicated to that partner (exclude moves shared
                // between partners, e.g misc entries or batch bank payments)
                let moves = move_lines.recs("move_id").await?;
                let dedicated_moves = moves
                    .filtered(|move_| {
                        let partner = partner.clone();
                        Box::pin(async move { Ok(move_.recs("partner_id").await? == partner) })
                    })
                    .await?;
                let mut ctx = Object::new();
                ctx.insert("bypass_lock_check".into(), super::BYPASS_LOCK_CHECK());
                dedicated_moves
                    .with_context(ctx)
                    .set("commercial_partner_id", id_or_false(&commercial_partner)?)
                    .await?;
                let mut log_kwargs = Object::new();
                log_kwargs.insert(
                    "body".into(),
                    v!("The commercial partner has been updated for all related accounting entries."),
                );
                partner.call("_message_log", &[], &log_kwargs).await?;
            }
        }

        if vals.contains_key("lang") {
            let sale_types = ret_value(
                recs.model("account.move").call("get_sale_types", &[v!(true)], &Object::new()).await?,
                "account.move.get_sale_types",
            )?;
            let draft_invoices = recs
                .model("account.move")
                .sudo(true)
                .search(
                    &v!([
                        v!(["partner_id", "in", Value::from_vec(ids_value_list(recs)?)]),
                        v!(["state", "=", "draft"]),
                        v!(["move_type", "in", sale_types]),
                    ]),
                    0,
                    None,
                    None,
                )
                .await?;
            // self.env.add_to_compute(Move._fields['narration'], draft_invoices)
            recs.env().add_to_compute(&field_key("account.move", "narration"), &draft_invoices)?;
        }
        Ok(Ret::None)
    }
}

method! {
    /// `create(self, vals_list)` (partner.py:892), `@api.model_create_multi`.
    pub async fn partner_create(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let vals_list: Vec<Value> = p.get("vals_list", Vec::new())?;
        p.done()?;
        let search_partner_mode = recs.env().context().get("res_partner_search_mode").and_then(Value::as_str);
        let is_customer = search_partner_mode == Some("customer");
        let is_supplier = search_partner_mode == Some("supplier");
        let mut new_vals_list = Vec::with_capacity(vals_list.len());
        for vals in vals_list {
            let mut vals = vals;
            if search_partner_mode.is_some() {
                if let Some(object) = vals.as_object_mut() {
                    if is_customer && !object.contains_key("customer_rank") {
                        object.insert("customer_rank".into(), v!(1));
                    } else if is_supplier && !object.contains_key("supplier_rank") {
                        object.insert("supplier_rank".into(), v!(1));
                    }
                }
            }
            new_vals_list.push(vals);
        }
        for vals in &mut new_vals_list {
            if let Some(object) = vals.as_object_mut() {
                if object.contains_key("invoice_edi_format") {
                    // The constraints on stored fields run before the inverse,
                    // so store the format they must see
                    let format = object.get("invoice_edi_format").cloned().unwrap_or(Value::Bool(false));
                    let store = if format.is_truthy() { format } else { v!("none") };
                    object.insert("invoice_edi_format_store".into(), store);
                }
            }
        }
        cx.call_super(recs, &[Value::from_vec(new_vals_list)], kwargs).await
    }
}

method! {
    /// `_unlink_if_partner_in_account_move(self)` (partner.py:909),
    /// `@api.ondelete(at_uninstall=False)`: prevent the deletion of a partner
    /// "Individual", child of a company if it is used in an `account.move`
    /// (all states, draft and posted).
    pub async fn _unlink_if_partner_in_account_move(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let moves = recs
            .sudo(true)
            .model("account.move")
            .search_count(
                &v!([
                    v!(["partner_id", "in", Value::from_vec(ids_value_list(recs)?)]),
                    v!(["state", "in", v!(["draft", "posted"])]),
                ]),
                None,
            )
            .await?;
        if moves > 0 {
            return Err(OdooError::user("The partner cannot be deleted because it is used in Accounting"));
        }
        Ok(Ret::None)
    }
}

method! {
    /// `_increase_rank(self, field, n=1)` (partner.py:922).
    pub async fn _increase_rank(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let field: String = p.get("field", String::new())?;
        let n: i64 = p.get("n", 1)?;
        p.done()?;
        // assert field in ('customer_rank', 'supplier_rank')
        if field != "customer_rank" && field != "supplier_rank" {
            return Err(OdooError::internal("field must be 'customer_rank' or 'supplier_rank'"));
        }
        if recs.is_empty() {
            return Ok(Ret::None);
        }
        let cr = recs.env().cr();
        // data = postcommit.data.setdefault(f'account.res.partner.increase_rank.{field}',
        //         defaultdict(int)) — the port keeps the pending ranks in the
        // request cache (postcommit.data has no slot in the port's Cursor;
        // see the status file)
        let data_key = format!("account.res.partner.increase_rank.{field}");
        let mut data: std::collections::HashMap<i64, i64> = std::collections::HashMap::new();
        {
            let cache = cr.cache.lock().map_err(|_| OdooError::internal("the cursor cache is poisoned"))?;
            if let Some(Value::Object(entries)) = cache.get(&data_key) {
                for (id, count) in entries {
                    if let (Some(id), Some(count)) = (id.parse::<i64>().ok(), count.as_i64()) {
                        data.insert(id, count);
                    }
                }
            }
        }
        let already_registered = !data.is_empty();
        for record in recs.sudo(true).iter() {
            // In case we already have a value, we will increase the rank in
            // postcommit to avoid serialization errors.  However, if the record
            // has a rank of 0, we increase it directly so that filtering on
            // partner_type is correctly set to customer or supplier.
            let current = record.get(&field).await?;
            let has_db_id = matches!(record.id(), Ok(id) if id.as_i64().is_some());
            if current.is_truthy() && has_db_id {
                let id = db_id(&record.id()?)?;
                *data.entry(id).or_insert(0) += n;
            } else {
                record.set(&field, Value::from(i64_of(&current, &field)? + n)).await?;
            }
        }
        {
            let mut cache = cr.cache.lock().map_err(|_| OdooError::internal("the cursor cache is poisoned"))?;
            let entries: Object = data
                .iter()
                .map(|(id, count)| (id.to_string(), Value::Int(*count)))
                .collect();
            cache.insert(data_key.clone(), Value::Object(entries));
        }
        if already_registered || data.is_empty() {
            return Ok(Ret::None);
        }

        // @postcommit.add def increase_partner_rank(): ...
        let cr = cr.clone();
        let registry = recs.env().registry().clone();
        let uid = recs.env().uid();
        let context = recs.env().context().clone();
        let model_name = recs.model_name().to_string();
        let field_for_hook = field.clone();
        let data_key = data_key.clone();
        cr.postcommit.add(move || {
            Box::pin(async move {
                let result: OdooResult<()> = async {
                    // with self.env.registry.cursor() as cr
                    let new_cr = registry.cursor(false).await?;
                    // self.env(cr=cr)[self._name].sudo().browse(data).with_context(prefetch_fields=False)
                    let env = Environment::new(new_cr, uid, context.clone(), false, registry.clone())?;
                    let data: Object = {
                        let cache =
                            cr.cache.lock().map_err(|_| OdooError::internal("the cursor cache is poisoned"))?;
                        match cache.get(&data_key) {
                            Some(Value::Object(entries)) => entries.clone(),
                            _ => Object::new(),
                        }
                    };
                    let ids: Vec<i64> = data.keys().filter_map(|id| id.parse::<i64>().ok()).collect();
                    let partners = env
                        .model(&model_name)
                        .sudo(true)
                        .browse(ids)
                        .with_context(vals! {"prefetch_fields": false});
                    for partner in partners.iter() {
                        let id = db_id(&partner.id()?)?;
                        let increment = data.get(&id.to_string()).and_then(Value::as_i64).unwrap_or(0);
                        let current = i64_of(&partner.get(&field_for_hook).await?, &field_for_hook)?;
                        partner.set(&field_for_hook, Value::from(current + increment)).await?;
                    }
                    // data.clear()
                    {
                        let mut cache =
                            cr.cache.lock().map_err(|_| OdooError::internal("the cursor cache is poisoned"))?;
                        cache.remove(&data_key);
                    }
                    Ok(())
                }
                .await;
                match result {
                    // except pgerrors.OperationalError: _logger.debug('Cannot update partner ranks.')
                    Err(err) if is_operational_sql_error(&err) => {
                        odoo::logging::Logger::new("odoo.addons.account.models.partner")
                            .debug("Cannot update partner ranks.");
                        Ok(())
                    }
                    other => other,
                }
            })
        });
        Ok(Ret::None)
    }
}

/// `except pgerrors.OperationalError`: the SQLSTATE classes psycopg2 maps to
/// `OperationalError` (08 connection, 40 transaction rollback, 53-58 server
/// errors).
fn is_operational_sql_error(err: &OdooError) -> bool {
    match err {
        OdooError::Sql(sql) => {
            let class = sql.code.get(0..2).unwrap_or_default();
            matches!(class, "08" | "40" | "53" | "54" | "55" | "57" | "58")
        }
        _ => false,
    }
}

method! {
    /// `_get_frontend_writable_fields(self)` (partner.py:957).
    pub async fn _get_frontend_writable_fields(recs: &Records, args: &[Value], kwargs: &Object, cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        // frontend_writable_fields = super()._get_frontend_writable_fields()
        let ret = cx.call_super(recs, args, kwargs).await?;
        let mut fields: Vec<Value> = match ret {
            Ret::Value(value) => value.as_slice().unwrap_or_default().to_vec(),
            _ => Vec::new(),
        };
        // frontend_writable_fields.update({'invoice_sending_method', 'invoice_edi_format'})
        for name in ["invoice_sending_method", "invoice_edi_format"] {
            if !fields.contains(&v!(name)) {
                fields.push(v!(name));
            }
        }
        Ok(Ret::Value(Value::from_vec(fields)))
    }
}

method! {
    /// `_get_vat_required_valid(self, company=None)` (partner.py:963): hook
    /// for determining VAT validity with more complex VAT requirements (like
    /// VIES).
    pub async fn _get_vat_required_valid(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        let mut p = Params::new(args, kwargs);
        let _company: Value = p.opt("company")?.unwrap_or(Value::Bool(false));
        p.done()?;
        recs.ensure_one()?;
        Ok(recs.get("has_vat").await?.into())
    }
}

method! {
    /// `get_partner_localisation_fields_required_to_invoice(self, country_id)`
    /// (partner.py:971), `@api.model`: returns the list of fields that needs
    /// to be filled when creating an invoice for the selected country. This
    /// is required for some flows that would allow a user to request an
    /// invoice from the portal. Using these, we can get their information and
    /// dynamically create form inputs based for the fields required legally
    /// for the company country_id. The returned fields must be of type
    /// ir.model.fields in order to handle translations.
    pub async fn get_partner_localisation_fields_required_to_invoice(
        recs: &Records,
        args: &[Value],
        kwargs: &Object,
        _cx: &mut MethodCtx,
    ) -> OdooResult<Ret> {
        let mut p = Params::new(args, kwargs);
        let _country_id: Value = p.get("country_id", Value::Bool(false))?;
        p.done()?;
        Ok(Ret::Value(v!([])))
    }
}

method! {
    /// `action_open_business_doc(self)` (partner.py:1273).
    pub async fn action_open_business_doc(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        recs.call("_get_records_action", &[], &Object::new()).await
    }
}

method! {
    /// The `selection=` lambda of `qr_code_method` (partner.py:364):
    /// `self.env['res.partner.bank'].get_available_qr_methods_in_sequence()`.
    /// The port registers the lambda as a method, the shape
    /// `SelectionSpec::Method` needs (the same convention as the
    /// `account_move` port; see the status file).
    pub async fn _selection_qr_code_method(recs: &Records, args: &[Value], kwargs: &Object, _cx: &mut MethodCtx)
        -> OdooResult<Ret>
    {
        Params::new(args, kwargs).done()?;
        let available = recs
            .model("res.partner.bank")
            .call("get_available_qr_methods_in_sequence", &[], &Object::new())
            .await?;
        Ok(Ret::Value(super::into_value(available)))
    }
}
